//! A client for the Notarize sidecar (`midnight/sidecar`, `docs/NOTARIZE.md`
//! §4): a Node process spoken to with line-delimited JSON-RPC 2.0 over its
//! stdin and stdout.
//!
//! Calls may overlap (a `status` while a `notarize` waits for its block): a
//! reader thread hands each answer to the call with its id, and passes
//! notifications (messages without an id, such as `submitted`) to a channel.
//! The sidecar's stderr is either passed through (the CLI) or captured: each
//! line is logged and the last few are kept for error messages.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// An error object the sidecar answered with. `name` is the stable code
/// (`NOT_SYNCED`, `NO_DUST`, …); see `midnight/sidecar/src/errors.ts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub name: String,
    pub message: String,
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.name)
    }
}

/// The call didn't get an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// The process ended (or closed its stdout). `stderr` holds its last
    /// lines when they were captured.
    Exited { stderr: String },
    /// No answer within the call's time limit. The process is left running.
    Timeout { method: String, after: Duration },
    /// Writing to the process failed, or it sent something that isn't JSON-RPC.
    Io(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::Exited { stderr } if stderr.is_empty() => {
                f.write_str("the sidecar stopped unexpectedly")
            }
            TransportError::Exited { stderr } => {
                write!(
                    f,
                    "the sidecar stopped unexpectedly; its last output:\n{stderr}"
                )
            }
            TransportError::Timeout { method, after } => {
                write!(f, "the sidecar didn't answer {method} within {after:?}")
            }
            TransportError::Io(why) => write!(f, "talking to the sidecar failed: {why}"),
        }
    }
}

impl std::error::Error for TransportError {}

/// A message from the sidecar without an id.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

/// What happens to the sidecar's stderr.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stderr {
    /// Shown on our own stderr (the CLI).
    Inherit,
    /// Read by us: logged at `info` level, last lines kept for errors.
    Capture,
}

/// Lines of stderr kept for error messages.
const STDERR_TAIL: usize = 40;

type Pending = HashMap<u64, Sender<Result<Value, RpcError>>>;

pub struct Sidecar {
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    pending: Arc<Mutex<Pending>>,
    exited: Arc<AtomicBool>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    next_id: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic while holding one of these locks leaves plain data behind;
    // carry on with it.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Sidecar {
    /// Start `node <main_js>` with stderr passed through (the CLI).
    pub fn spawn(node: &str, main_js: &Path) -> anyhow::Result<Self> {
        let (sidecar, _notifications) =
            Self::spawn_with(node, &[main_js.as_os_str()], Stderr::Inherit)?;
        Ok(sidecar)
    }

    /// Start `program args…`. Returns the client and the notifications it
    /// receives (dropping the receiver just discards them).
    pub fn spawn_with(
        program: &str,
        args: &[&std::ffi::OsStr],
        stderr: Stderr,
    ) -> anyhow::Result<(Self, Receiver<Notification>)> {
        use anyhow::Context as _;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(match stderr {
                Stderr::Inherit => Stdio::inherit(),
                Stderr::Capture => Stdio::piped(),
            })
            .spawn()
            .with_context(|| {
                let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
                format!("starting {program} {}", args.join(" "))
            })?;
        let stdin = child.stdin.take().context("sidecar stdin")?;
        let stdout = child.stdout.take().context("sidecar stdout")?;
        let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(err) = child.stderr.take() {
            let tail = stderr_tail.clone();
            std::thread::Builder::new()
                .name("sidecar-stderr".into())
                .spawn(move || read_stderr(err, &tail))
                .context("starting the sidecar's stderr reader")?;
        }
        let pending: Arc<Mutex<Pending>> = Arc::default();
        let exited = Arc::new(AtomicBool::new(false));
        let (notify_tx, notify_rx) = mpsc::channel();
        {
            let pending = pending.clone();
            let exited = exited.clone();
            std::thread::Builder::new()
                .name("sidecar-stdout".into())
                .spawn(move || read_stdout(stdout, &pending, &exited, &notify_tx))
                .context("starting the sidecar's stdout reader")?;
        }
        Ok((
            Self {
                child: Mutex::new(child),
                stdin: Mutex::new(Some(stdin)),
                pending,
                exited,
                stderr_tail,
                next_id: AtomicU64::new(1),
            },
            notify_rx,
        ))
    }

    /// Whether the process has stopped talking (exited or closed stdout).
    pub fn has_exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    /// The last captured stderr lines, oldest first.
    pub fn stderr_tail(&self) -> String {
        lock(&self.stderr_tail)
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Call `method` and wait for its answer, at most `timeout` (`None`:
    /// no limit). The outer error is the transport; the inner one is the
    /// sidecar's own answer.
    ///
    /// `params` may hold the seed (`init`): it is written to the pipe only,
    /// and never included in an error message.
    pub fn call_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
    ) -> Result<Result<Value, RpcError>, TransportError> {
        if self.has_exited() {
            return Err(self.exited_error());
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        lock(&self.pending).insert(id, tx);
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let written = {
            let mut stdin = lock(&self.stdin);
            match stdin.as_mut() {
                Some(stdin) => writeln!(stdin, "{line}")
                    .and_then(|()| stdin.flush())
                    .map_err(|e| TransportError::Io(format!("sending {method}: {e}"))),
                None => Err(TransportError::Io("the sidecar's stdin is closed".into())),
            }
        };
        if let Err(e) = written {
            lock(&self.pending).remove(&id);
            return Err(if self.has_exited() {
                self.exited_error()
            } else {
                e
            });
        }
        let answer = match timeout {
            Some(after) => rx.recv_timeout(after).map_err(|e| match e {
                RecvTimeoutError::Timeout => TransportError::Timeout {
                    method: method.to_string(),
                    after,
                },
                RecvTimeoutError::Disconnected => self.exited_error(),
            }),
            None => rx.recv().map_err(|_| self.exited_error()),
        };
        if answer.is_err() {
            lock(&self.pending).remove(&id);
        }
        answer
    }

    /// [`Sidecar::call_timeout`] without a time limit, with errors as
    /// `anyhow` (the CLI).
    pub fn call(&self, method: &str, params: Value) -> anyhow::Result<Result<Value, RpcError>> {
        Ok(self.call_timeout(method, params, None)?)
    }

    fn exited_error(&self) -> TransportError {
        // Give the stderr reader a moment to collect the last words.
        std::thread::sleep(Duration::from_millis(50));
        TransportError::Exited {
            stderr: self.stderr_tail(),
        }
    }

    /// Ask the sidecar to stop and wait for it (killed after `grace`).
    pub fn shutdown(&self, grace: Duration) -> anyhow::Result<()> {
        let deadline = Instant::now() + grace;
        let asked = if self.has_exited() {
            Ok(Ok(Value::Null))
        } else {
            self.call_timeout("shutdown", json!({}), Some(grace))
        };
        drop(lock(&self.stdin).take());
        loop {
            if let Some(status) = lock(&self.child).try_wait()? {
                if let Ok(Err(e)) = asked {
                    anyhow::bail!("shutdown: {e}");
                }
                if !status.success() {
                    anyhow::bail!("the sidecar exited with {status}");
                }
                return Ok(());
            }
            if Instant::now() >= deadline {
                let mut child = lock(&self.child);
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("the sidecar didn't stop within {grace:?}; killed it");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Stop the process now, without asking.
    pub fn kill(&self) {
        drop(lock(&self.stdin).take());
        let mut child = lock(&self.child);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        // Closing stdin makes the sidecar shut down; don't leave it running.
        drop(lock(&self.stdin).take());
        let child = self
            .child
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(200));
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
        }
        let _ = child.wait();
    }
}

fn read_stdout(
    stdout: impl Read,
    pending: &Mutex<Pending>,
    exited: &AtomicBool,
    notifications: &Sender<Notification>,
) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            log::warn!("sidecar: ignoring a line that isn't JSON");
            continue;
        };
        match msg.get("id").and_then(Value::as_u64) {
            Some(id) => {
                if let Some(tx) = lock(pending).remove(&id) {
                    let _ = tx.send(parse_reply(&msg));
                }
            }
            None => {
                if let Some(method) = msg.get("method").and_then(Value::as_str) {
                    let _ = notifications.send(Notification {
                        method: method.to_string(),
                        params: msg.get("params").cloned().unwrap_or(Value::Null),
                    });
                }
            }
        }
    }
    exited.store(true, Ordering::SeqCst);
    // Dropping the senders wakes every waiting call with "exited".
    lock(pending).clear();
}

fn read_stderr(stderr: impl Read, tail: &Mutex<VecDeque<String>>) {
    for line in BufReader::new(stderr).lines() {
        let Ok(line) = line else { break };
        log::info!("sidecar: {line}");
        let mut tail = lock(tail);
        if tail.len() == STDERR_TAIL {
            tail.pop_front();
        }
        tail.push_back(line);
    }
}

fn parse_reply(reply: &Value) -> Result<Value, RpcError> {
    if let Some(err) = reply.get("error") {
        return Err(RpcError {
            code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
            name: err
                .pointer("/data/code")
                .and_then(Value::as_str)
                .unwrap_or("UNKNOWN")
                .to_string(),
            message: err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        });
    }
    Ok(reply.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn replies() {
        assert_eq!(
            parse_reply(&json!({"jsonrpc":"2.0","id":1,"result":{"ok":true}})),
            Ok(json!({"ok": true}))
        );
        assert_eq!(
            parse_reply(
                &json!({"jsonrpc":"2.0","id":1,"error":{"code":-32012,"message":"no DUST","data":{"code":"NO_DUST"}}})
            ),
            Err(RpcError {
                code: -32012,
                name: "NO_DUST".into(),
                message: "no DUST".into()
            })
        );
    }

    /// Write a shell script into a fresh temp dir and return its path.
    #[cfg(unix)]
    pub(crate) fn script(name: &str, body: &str) -> std::path::PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "metis-sidecar-{}-{}-{name}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake.sh");
        std::fs::write(&path, body).unwrap();
        path
    }

    /// A stand-in sidecar written in shell: answers each line with a canned
    /// reply carrying the request's id, and an unrelated notification first.
    #[cfg(unix)]
    #[test]
    fn talks_line_delimited_json_rpc() {
        let script = script(
            "basic",
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  echo '{"jsonrpc":"2.0","method":"progress","params":{"n":1}}'
  case "$line" in
    *'"shutdown"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"ok\":true}}"; exit 0 ;;
    *'"fail"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-32010,\"message\":\"wait\",\"data\":{\"code\":\"NOT_SYNCED\"}}}" ;;
    *) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"echo\":$id}}" ;;
  esac
done
"#,
        );
        let (s, notes) = Sidecar::spawn_with("sh", &[script.as_os_str()], Stderr::Capture).unwrap();
        assert_eq!(s.call("a", json!({})).unwrap(), Ok(json!({"echo": 1})));
        assert_eq!(s.call("b", json!({})).unwrap(), Ok(json!({"echo": 2})));
        let err = s.call("fail", json!({})).unwrap().unwrap_err();
        assert_eq!(err.name, "NOT_SYNCED");
        assert_eq!(
            notes.recv_timeout(Duration::from_secs(5)).unwrap(),
            Notification {
                method: "progress".into(),
                params: json!({"n": 1})
            }
        );
        s.shutdown(Duration::from_secs(5)).unwrap();
    }

    /// Answers come back out of order; each call gets its own.
    #[cfg(unix)]
    #[test]
    fn overlapping_calls_get_their_own_answers() {
        // "slow" is answered only after the next request has been answered.
        let script = script(
            "overlap",
            r#"held=""
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  case "$line" in
    *'"slow"'*) held=$id ;;
    *) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":\"fast\"}"
       if [ -n "$held" ]; then echo "{\"jsonrpc\":\"2.0\",\"id\":$held,\"result\":\"slow\"}"; held=""; fi ;;
  esac
done
"#,
        );
        let (s, _) = Sidecar::spawn_with("sh", &[script.as_os_str()], Stderr::Capture).unwrap();
        let s = Arc::new(s);
        let slow = {
            let s = s.clone();
            std::thread::spawn(move || s.call("slow", json!({})).unwrap())
        };
        // Make sure "slow" was written first.
        while lock(&s.pending).is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.call("fast", json!({})).unwrap(), Ok(json!("fast")));
        assert_eq!(slow.join().unwrap(), Ok(json!("slow")));
    }

    #[cfg(unix)]
    #[test]
    fn exit_and_timeout_are_reported() {
        let script = script(
            "dies",
            r#"echo 'boom: something broke' >&2
read -r line
case "$line" in
  *'"hang"'*) sleep 30 ;;
esac
exit 3
"#,
        );
        let (s, _) = Sidecar::spawn_with("sh", &[script.as_os_str()], Stderr::Capture).unwrap();
        let err = s
            .call_timeout("die", json!({}), Some(Duration::from_secs(10)))
            .unwrap_err();
        match err {
            TransportError::Exited { stderr } => assert!(stderr.contains("boom"), "{stderr}"),
            other => panic!("expected Exited, got {other:?}"),
        }
        assert!(s.has_exited());
        // Calls after the exit fail at once.
        assert!(matches!(
            s.call_timeout("again", json!({}), None),
            Err(TransportError::Exited { .. })
        ));

        let (s, _) = Sidecar::spawn_with("sh", &[script.as_os_str()], Stderr::Capture).unwrap();
        let err = s
            .call_timeout("hang", json!({}), Some(Duration::from_millis(200)))
            .unwrap_err();
        assert!(matches!(err, TransportError::Timeout { .. }), "{err:?}");
        s.kill();
    }
}
