//! A client for the Notarize sidecar (`midnight/sidecar`, `docs/NOTARIZE.md`
//! §4): a Node process spoken to with line-delimited JSON-RPC 2.0 over its
//! stdin and stdout. Its stderr is passed through (it logs there).
//!
//! Phase N2 uses it only from the development command
//! `metis notarize --dev-sidecar`; N3 builds the app's process management on it.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

/// An error object the sidecar answered with. `name` is the stable code
/// (`NOT_SYNCED`, `NO_DUST`, …); see `midnight/sidecar/src/errors.ts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub name: String,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.name)
    }
}

pub struct Sidecar {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Sidecar {
    /// Start `node <main_js>`.
    pub fn spawn(node: &str, main_js: &Path) -> Result<Self> {
        let mut child = Command::new(node)
            .arg(main_js)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("starting {node} {}", main_js.display()))?;
        let stdin = child.stdin.take().context("sidecar stdin")?;
        let stdout = BufReader::new(child.stdout.take().context("sidecar stdout")?);
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout,
            next_id: 1,
        })
    }

    /// Call `method` and wait for its answer. The outer error is a broken
    /// pipe or protocol; the inner one is the sidecar's own answer.
    ///
    /// `params` may hold the seed (`init`): it is written to the pipe only,
    /// and never included in an error message.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Result<Value, RpcError>> {
        let id = self.next_id;
        self.next_id += 1;
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let stdin = self.stdin.as_mut().context("sidecar stdin is closed")?;
        writeln!(stdin, "{line}")
            .and_then(|()| stdin.flush())
            .with_context(|| format!("sending {method} to the sidecar"))?;
        loop {
            let mut reply = String::new();
            let n = self
                .stdout
                .read_line(&mut reply)
                .with_context(|| format!("reading the sidecar's answer to {method}"))?;
            if n == 0 {
                bail!("the sidecar exited before answering {method}");
            }
            let reply: Value = serde_json::from_str(&reply)
                .with_context(|| format!("the sidecar's answer to {method} is not JSON"))?;
            // Notifications and answers to other ids are skipped.
            if reply.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            return Ok(parse_reply(&reply));
        }
    }

    /// Ask the sidecar to stop and wait for it (killed after `grace`).
    pub fn shutdown(mut self, grace: Duration) -> Result<()> {
        let asked = self.call("shutdown", json!({}));
        drop(self.stdin.take());
        let deadline = Instant::now() + grace;
        loop {
            if let Some(status) = self.child.try_wait()? {
                asked?.map_err(|e| anyhow::anyhow!("shutdown: {e}"))?;
                if !status.success() {
                    bail!("the sidecar exited with {status}");
                }
                return Ok(());
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                bail!("the sidecar didn't stop within {grace:?}; killed it");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        // Closing stdin makes the sidecar shut down; don't leave it running.
        drop(self.stdin.take());
        if matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(200));
            if matches!(self.child.try_wait(), Ok(None)) {
                let _ = self.child.kill();
            }
        }
        let _ = self.child.wait();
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
mod tests {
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

    /// A stand-in sidecar written in shell: answers each line with a canned
    /// reply carrying the request's id, and an unrelated notification first.
    #[cfg(unix)]
    #[test]
    fn talks_line_delimited_json_rpc() {
        let dir = std::env::temp_dir().join(format!("metis-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake.sh");
        std::fs::write(
            &script,
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  echo '{"jsonrpc":"2.0","method":"progress","params":{}}'
  case "$line" in
    *'"shutdown"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"ok\":true}}"; exit 0 ;;
    *'"fail"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-32010,\"message\":\"wait\",\"data\":{\"code\":\"NOT_SYNCED\"}}}" ;;
    *) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"echo\":$id}}" ;;
  esac
done
"#,
        )
        .unwrap();
        let mut s = Sidecar::spawn("sh", &script).unwrap();
        assert_eq!(s.call("a", json!({})).unwrap(), Ok(json!({"echo": 1})));
        assert_eq!(s.call("b", json!({})).unwrap(), Ok(json!({"echo": 2})));
        let err = s.call("fail", json!({})).unwrap().unwrap_err();
        assert_eq!(err.name, "NOT_SYNCED");
        s.shutdown(Duration::from_secs(5)).unwrap();
    }
}
