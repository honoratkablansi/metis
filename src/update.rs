//! Check for a newer release on GitHub and, on Windows installs made by the
//! setup, update by running the new setup.
//!
//! Only runs when the user presses **Check for Updates** (About); Metis makes
//! no network calls on its own. The release comes from GitHub's
//! "latest release" API. The setup is downloaded to the temp dir and checked
//! against the size and SHA-256 digest GitHub reports for it before it runs.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use sha2::{Digest, Sha256};

use crate::ui::theme;
use crate::workspace::Workspace;

/// `owner/repo` the releases come from.
pub const REPO: &str = "honoratkablansi/metis";
const API_LATEST: &str = "https://api.github.com/repos/honoratkablansi/metis/releases/latest";
/// Upper bound on the API reply (a release with a few assets is ~10 KB).
const MAX_API_BYTES: u64 = 1 << 20;
/// Upper bound on a setup download.
const MAX_SETUP_BYTES: u64 = 512 << 20;

/// The newest published release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Tag without the leading `v`, e.g. `0.1.6`.
    pub version: String,
    /// The release's page on GitHub.
    pub page: String,
    /// The Windows setup asset, when the release has one.
    pub setup: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex SHA-256, from the asset's `digest` (`sha256:<hex>`).
    pub sha256: Option<String>,
}

/// What [`check`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    UpToDate { latest: String },
    Available(Release),
}

/// The running version, as About shows it.
pub fn current_version() -> &'static str {
    env!("METIS_VERSION")
}

fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .user_agent(format!("metis/{}", current_version()))
        .tls_config(tls)
        .build()
        .into()
}

/// Ask GitHub for the latest release and compare it with this build.
pub fn check() -> Result<Check> {
    // METIS_UPDATE_API points the check at another server (testing).
    let url = std::env::var("METIS_UPDATE_API").unwrap_or_else(|_| API_LATEST.to_string());
    let mut response = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|err| anyhow!("can't reach GitHub: {err}"))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_API_BYTES)
        .read_to_string()
        .context("reading GitHub's reply")?;
    match status {
        200 => {}
        // No published release, or the repository isn't public.
        404 => bail!("no published release found at github.com/{REPO}"),
        403 | 429 => bail!("GitHub is rate-limiting update checks; try again later"),
        _ => bail!("GitHub answered HTTP {status}"),
    }
    let release = parse_release(&text)?;
    Ok(if is_newer(&release.version, current_version()) {
        Check::Available(release)
    } else {
        Check::UpToDate {
            latest: release.version,
        }
    })
}

/// Parse GitHub's release JSON.
pub fn parse_release(json: &str) -> Result<Release> {
    let v: serde_json::Value = serde_json::from_str(json).context("GitHub's reply isn't JSON")?;
    let tag = v["tag_name"]
        .as_str()
        .ok_or_else(|| anyhow!("GitHub's reply has no tag"))?;
    let version = tag.strip_prefix('v').unwrap_or(tag).to_string();
    let page = v["html_url"].as_str().unwrap_or_default().to_string();
    let setup = v["assets"].as_array().and_then(|assets| {
        assets.iter().find_map(|a| {
            let name = a["name"].as_str()?;
            if !(name.ends_with("-setup-x86_64.exe")) {
                return None;
            }
            Some(Asset {
                name: name.to_string(),
                url: a["browser_download_url"].as_str()?.to_string(),
                size: a["size"].as_u64()?,
                sha256: a["digest"]
                    .as_str()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .map(|h| h.to_ascii_lowercase()),
            })
        })
    });
    Ok(Release {
        version,
        page,
        setup,
    })
}

/// `x.y.z` of a version string: `0.1.5`, `v0.1.5`, `0.1.5-2-gabc1234`,
/// `0.0.0-dev+abc1234`. `None` when it doesn't start with three numbers.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let v = version.strip_prefix('v').unwrap_or(version);
    let core = v.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let n = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(n)
}

/// Whether release `latest` is newer than the running `current`. Builds
/// past a tag (`0.1.5-2-g…`) count as that tag. Unparsable versions never
/// count as newer.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (numbers(latest), numbers(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Whether this copy was installed by the Windows setup (the Inno Setup
/// uninstaller sits next to it). The portable `.exe` and Linux builds
/// can't update themselves; they get a link to the release page instead.
pub fn installed_by_setup() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .is_some_and(|dir| dir.join("unins000.exe").is_file())
}

/// Download `asset` to the temp dir and check its size and digest.
/// `progress` gets the bytes read so far.
pub fn download(asset: &Asset, mut progress: impl FnMut(u64)) -> Result<PathBuf> {
    if asset.size > MAX_SETUP_BYTES {
        bail!("the setup is unexpectedly large ({} bytes)", asset.size);
    }
    let Some(expected) = asset.sha256.clone() else {
        bail!("GitHub gave no checksum for {}; not running it", asset.name);
    };
    if asset.name.contains(['/', '\\']) || asset.name.starts_with('.') {
        bail!("unexpected asset name {:?}", asset.name);
    }
    let dir = std::env::temp_dir().join("metis-update");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(&asset.name);
    let part = dir.join(format!("{}.part", asset.name));

    let mut response = agent()
        .get(&asset.url)
        .call()
        .map_err(|err| anyhow!("downloading {}: {err}", asset.name))?;
    if !response.status().is_success() {
        bail!(
            "downloading {}: GitHub answered HTTP {}",
            asset.name,
            response.status().as_u16()
        );
    }
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_SETUP_BYTES)
        .reader();
    let mut file =
        std::fs::File::create(&part).with_context(|| format!("creating {}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("downloading {}", asset.name))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])
            .with_context(|| format!("writing {}", part.display()))?;
        total += n as u64;
        progress(total);
    }
    file.sync_all().ok();
    drop(file);
    let actual = hex(&hasher.finalize());
    if total != asset.size || actual != expected {
        let _ = std::fs::remove_file(&part);
        bail!(
            "the downloaded setup doesn't match the release (size {total} of {}, checksum {})",
            asset.size,
            if actual == expected { "ok" } else { "differs" }
        );
    }
    std::fs::rename(&part, &path).with_context(|| format!("saving {}", path.display()))?;
    Ok(path)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Start the downloaded setup as an update: no wizard pages, it closes
/// Metis if still open, installs over the current copy (same folder and
/// shortcuts), and starts Metis again (`/UPDATE=1`, see
/// `packaging/metis.iss`). The caller quits right after.
pub fn run_setup(setup: &Path) -> Result<()> {
    std::process::Command::new(setup)
        .args([
            "/SILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/UPDATE=1",
        ])
        .spawn()
        .with_context(|| format!("starting {}", setup.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("0.1.6", "0.1.5"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.5", "0.1.5"));
        assert!(!is_newer("0.1.4", "0.1.5"));
        // Builds past a tag count as the tag.
        assert!(!is_newer("0.1.5", "0.1.5-3-g9de4da6"));
        assert!(is_newer("0.1.6", "0.1.5-3-g9de4da6"));
        // Branch builds from CI.
        assert!(is_newer("0.1.6", "0.0.0-dev+abc1234"));
        // Garbage never triggers an update.
        assert!(!is_newer("latest", "0.1.5"));
        assert!(!is_newer("0.1", "0.0.1"));
        assert!(!is_newer("0.1.6", "unknown"));
    }

    #[test]
    fn parses_a_release_and_finds_the_setup() {
        let json = r#"{
            "tag_name": "v0.1.6",
            "html_url": "https://github.com/honoratkablansi/metis/releases/tag/v0.1.6",
            "assets": [
                {"name": "metis-v0.1.6-x86_64.AppImage", "size": 1,
                 "browser_download_url": "https://example.invalid/a", "digest": "sha256:aa"},
                {"name": "metis-v0.1.6-setup-x86_64.exe", "size": 8407193,
                 "browser_download_url": "https://example.invalid/setup.exe",
                 "digest": "sha256:0177C96FFDAEB059544AC72AD69E35E471B1B70C85D60953D8AFDA7B6E5B489F"},
                {"name": "metis-v0.1.6-x86_64.exe", "size": 2,
                 "browser_download_url": "https://example.invalid/b", "digest": null}
            ]
        }"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, "0.1.6");
        assert!(r.page.ends_with("/v0.1.6"));
        let s = r.setup.unwrap();
        assert_eq!(s.name, "metis-v0.1.6-setup-x86_64.exe");
        assert_eq!(s.size, 8407193);
        assert_eq!(
            s.sha256.as_deref(),
            Some("0177c96ffdaeb059544ac72ad69e35e471b1b70c85d60953d8afda7b6e5b489f")
        );
    }

    #[test]
    fn a_release_without_setup_or_digest() {
        let r = parse_release(r#"{"tag_name":"0.2.0","html_url":"u","assets":[]}"#).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert!(r.setup.is_none());
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_err());
    }

    /// Serve `body` once over plain HTTP on a free local port.
    fn serve_once(body: Vec<u8>) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });
        format!("http://{addr}/setup.exe")
    }

    fn asset_for(body: &[u8], url: String, sha256: Option<String>, name: &str) -> Asset {
        Asset {
            name: name.into(),
            url,
            size: body.len() as u64,
            sha256,
        }
    }

    #[test]
    fn download_checks_the_digest() {
        let body = b"pretend setup".repeat(10_000);
        let good = hex(&Sha256::digest(&body));

        let name = format!("metis-test-{}-ok-setup-x86_64.exe", std::process::id());
        let url = serve_once(body.clone());
        let mut seen = 0;
        let path = download(&asset_for(&body, url, Some(good), &name), |n| seen = n).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(seen, body.len() as u64);
        std::fs::remove_file(path).unwrap();

        // A wrong digest: refused, and nothing is left to run.
        let name = format!("metis-test-{}-bad-setup-x86_64.exe", std::process::id());
        let url = serve_once(body.clone());
        let err = download(&asset_for(&body, url, Some("00".repeat(32)), &name), |_| {})
            .unwrap_err()
            .to_string();
        assert!(err.contains("doesn't match"), "{err}");
        let dir = std::env::temp_dir().join("metis-update");
        assert!(!dir.join(&name).exists());
        assert!(!dir.join(format!("{name}.part")).exists());

        // No digest from GitHub: refused before downloading.
        let err = download(
            &asset_for(&body, "http://127.0.0.1:9/x".into(), None, &name),
            |_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("no checksum"), "{err}");
    }

    #[test]
    fn not_installed_by_setup_off_windows() {
        if !cfg!(windows) {
            assert!(!installed_by_setup());
        }
    }
}

// ----- About: Check for Updates ---------------------------------------------

/// Where the About dialog's update check stands.
#[derive(Clone, Debug, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate(String),
    Available(Release),
    /// Downloading the setup; bytes so far are in [`UpdateUi::progress`].
    Downloading(Release),
    Failed(String),
}

#[derive(Default)]
pub struct UpdateUi {
    pub state: UpdateState,
    progress: Arc<AtomicU64>,
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.)
}

impl Workspace {
    fn update_check(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.update.state,
            UpdateState::Checking | UpdateState::Downloading(_)
        ) {
            return;
        }
        self.update.state = UpdateState::Checking;
        cx.notify();
        let task = cx.background_executor().spawn(async move { check() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.update.state = match result {
                    Ok(Check::UpToDate { latest }) => UpdateState::UpToDate(latest),
                    Ok(Check::Available(release)) => UpdateState::Available(release),
                    Err(err) => UpdateState::Failed(format!("{err:#}")),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Download the setup, then run it and quit (Windows setup installs).
    fn update_install(&mut self, release: Release, cx: &mut Context<Self>) {
        let Some(asset) = release.setup.clone() else {
            return;
        };
        self.update.progress.store(0, Ordering::Relaxed);
        self.update.state = UpdateState::Downloading(release);
        cx.notify();
        let progress = self.update.progress.clone();
        let task = cx.background_executor().spawn(async move {
            download(&asset, |n| progress.store(n, Ordering::Relaxed))
                .and_then(|path| run_setup(&path))
        });
        // Repaint the progress while downloading.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let busy = this
                    .update(cx, |this, cx| {
                        cx.notify();
                        matches!(this.update.state, UpdateState::Downloading(_))
                    })
                    .unwrap_or(false);
                if !busy {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                // The setup closes and replaces this copy, then starts the
                // new one.
                Ok(()) => cx.quit(),
                Err(err) => {
                    this.update.state = UpdateState::Failed(format!("{err:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The update section of the About dialog.
    pub fn render_update_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let line = |text: String, color| {
            div()
                .text_xs()
                .text_color(color)
                .text_center()
                .max_w(px(300.))
                .child(text)
        };
        let check_button = |label: &'static str, busy: bool, cx: &mut Context<Self>| {
            Button::new("update-check")
                .label(label)
                .small()
                .outline()
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.update_check(cx)))
        };
        let mut col = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(4.));
        match self.update.state.clone() {
            UpdateState::Idle => {
                col = col.child(check_button("Check for Updates", false, cx));
            }
            UpdateState::Checking => {
                col = col.child(check_button("Checking…", true, cx));
            }
            UpdateState::UpToDate(latest) => {
                col = col
                    .child(line(
                        format!("Metis is up to date (latest release {latest})."),
                        t.text_muted,
                    ))
                    .child(check_button("Check Again", false, cx));
            }
            UpdateState::Failed(err) => {
                col = col
                    .child(line(format!("Couldn't check for updates: {err}"), t.danger))
                    .child(check_button("Try Again", false, cx));
            }
            UpdateState::Available(release) => {
                col = col.child(line(
                    format!("Metis {} is available.", release.version),
                    t.text,
                ));
                let page = release.page.clone();
                let mut buttons = div().flex().gap(px(8.));
                if installed_by_setup() && release.setup.is_some() {
                    let size = release.setup.as_ref().map(|a| a.size).unwrap_or(0);
                    col = col.child(line(
                        format!(
                            "Update downloads the setup ({}), closes Metis, installs it over this copy and starts Metis again. Your tasks stay as they are.",
                            mb(size)
                        ),
                        t.text_muted,
                    ));
                    let r = release.clone();
                    buttons = buttons.child(
                        Button::new("update-install")
                            .label("Update and Restart")
                            .small()
                            .primary()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_install(r.clone(), cx)
                            })),
                    );
                } else {
                    col = col.child(line(
                        "Download it from the release page.".into(),
                        t.text_muted,
                    ));
                }
                buttons = buttons.child(
                    Button::new("update-page")
                        .label("Release Page")
                        .small()
                        .outline()
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                );
                col = col.child(buttons);
            }
            UpdateState::Downloading(release) => {
                let got = self.update.progress.load(Ordering::Relaxed);
                let total = release.setup.as_ref().map(|a| a.size).unwrap_or(0);
                col = col.child(line(
                    format!(
                        "Downloading Metis {}… {} of {}",
                        release.version,
                        mb(got),
                        mb(total)
                    ),
                    t.text_muted,
                ));
            }
        }
        col.id(SharedString::from("update-section"))
            .into_any_element()
    }
}
