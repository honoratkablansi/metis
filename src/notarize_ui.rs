//! Notarize in the app (phase N3, `docs/NOTARIZE.md` §7): Preferences →
//! Accounts → Midnight, the Notarize dialog, the details panel tile, the
//! status bar indicator, and the background work behind them.
//!
//! Everything that blocks (keyring, the backend, the indexer) runs on GPUI's
//! background executor; results come back to the UI thread, which owns the
//! database. While Notarize is off, nothing here starts or polls anything.
//! The backend (native by default, the sidecar as a developer option) is
//! behind [`Notary`]; only a few rows differ (no proof server row, no NIGHT
//! balance and no DUST registration with the native one yet).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, FontWeight, SharedString, Window, div, prelude::*,
    px,
};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};

use crate::notarize::{
    self, Event, Notary, NotaryConfig, NotaryError, Phase, Recorded, ResumeStep, Step,
    WalletStatus, format_amount,
};
use crate::notary::{self, Target};
use crate::seed::{self, Seed};
use crate::settings::{MidnightNetwork, NotaryBackend, Settings};
use crate::store::{Id, Notarization, NotarizationStatus, Store};
use crate::ui::{self, MenuItem, group, icon, pref_row, switch, theme};
use crate::workspace::{Modal, PrefPage, Workspace};

/// How often the wallet status is refreshed while Notarize is on.
const STATUS_EVERY: Duration = Duration::from_secs(20);
/// How often unfinished notarizations are checked again.
const RESUME_EVERY: Duration = Duration::from_secs(30);

/// Text inputs of the Advanced group.
pub struct NotarizeInputs {
    pub contract: Entity<InputState>,
    pub node: Entity<InputState>,
    pub indexer: Entity<InputState>,
    pub proof_server: Entity<InputState>,
    pub blockfrost: Entity<InputState>,
    pub restore: Entity<InputState>,
}

/// Notarize state kept by the workspace.
pub struct NotarizeUi {
    /// Running while Notarize is enabled and its settings are usable.
    pub notary: Option<Arc<Notary>>,
    /// Why the settings can't be used (shown on the Midnight page).
    pub config_error: Option<String>,
    pub status: Option<WalletStatus>,
    pub status_error: Option<String>,
    status_busy: bool,
    status_at: Option<Instant>,
    resume_at: Option<Instant>,
    /// Rows being sent now.
    pub busy: Vec<Id>,
    /// A wallet action in progress ("Registering for DUST…").
    pub action: Option<&'static str>,
    /// Events from the backend, drained on the UI thread.
    events: Arc<Mutex<Vec<Event>>>,
    /// The step each notarization being sent has reached, by commitment.
    progress: Vec<([u8; 32], Step)>,
    /// The recovery phrase while the dialog shows it.
    pub phrase: Option<String>,
    /// Bumped whenever the notary is replaced, so late results are ignored.
    generation: u64,
    ticking: bool,
    pub inputs: NotarizeInputs,
    /// Refill the Advanced inputs at the next render (a deploy changed the
    /// contract address; filling them needs the window).
    pub reload_inputs: bool,
}

impl NotarizeUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Workspace>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let inputs = NotarizeInputs {
            contract: input(
                "Built-in default (Preview), or a contract address (hex)",
                window,
                cx,
            ),
            node: input("Built-in default", window, cx),
            indexer: input("Built-in default", window, cx),
            proof_server: input("http://127.0.0.1:6300", window, cx),
            blockfrost: input("Project token (preprod only)", window, cx),
            restore: cx.new(|cx| {
                InputState::new(window, cx)
                    .multi_line(true)
                    .auto_grow(3, 6)
                    .placeholder("24 words, separated by spaces")
            }),
        };
        Self {
            notary: None,
            config_error: None,
            status: None,
            status_error: None,
            status_busy: false,
            status_at: None,
            resume_at: None,
            busy: vec![],
            action: None,
            events: Arc::default(),
            progress: vec![],
            phrase: None,
            generation: 0,
            reload_inputs: false,
            ticking: false,
            inputs,
        }
    }
}

/// The local time of a block, `19 Nov 2026 14:02`.
pub fn local_block_time(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms).map_or_else(
        || format!("{ms} ms"),
        |t| {
            t.with_timezone(&Local)
                .format("%-d %b %Y %H:%M")
                .to_string()
        },
    )
}

/// `mn_addr_undeployed1abc…wxyz`.
fn short_address(a: &str) -> String {
    let chars: Vec<char> = a.chars().collect();
    if chars.len() <= 28 {
        return a.to_string();
    }
    let head: String = chars[..20].iter().collect();
    let tail: String = chars[chars.len() - 6..].iter().collect();
    format!("{head}…{tail}")
}

/// `busy`: being sent now, at this step if the backend said.
fn status_text(n: &Notarization, busy: Option<Option<Step>>) -> String {
    match n.status {
        _ if busy.is_some() => busy.flatten().map_or("Sending…", Step::label).to_string(),
        NotarizationStatus::Confirmed => match (n.block_time_ms, n.block_height) {
            (Some(ms), Some(h)) => format!("{} · block {h}", local_block_time(ms)),
            (None, Some(h)) => format!("block {h}"),
            _ => "Confirmed".into(),
        },
        NotarizationStatus::Submitted => "Waiting for a block…".into(),
        NotarizationStatus::Pending => "Waiting to be sent".into(),
        NotarizationStatus::Failed => {
            format!("Failed: {}", n.error.as_deref().unwrap_or("unknown error"))
        }
    }
}

/// File name for a proof: the title, made safe.
fn proof_file_name(n: &Notarization) -> String {
    let title = notary::snapshot_title(&n.snapshot).unwrap_or_else(|| "notarization".into());
    let safe: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe = safe.trim_matches('-');
    let safe: String = safe.chars().take(60).collect();
    let safe = if safe.is_empty() {
        "notarization".to_string()
    } else {
        safe
    };
    format!("{safe}.metis-proof.json")
}

impl Workspace {
    // ----- lifecycle --------------------------------------------------------

    /// Match the running sidecar to the settings: start a notary when
    /// Notarize is on (the process itself starts on the first call), stop it
    /// when it's off or its settings changed. Call after any change to the
    /// Notarize settings.
    pub fn notarize_sync(&mut self, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().notarize.clone();
        if !settings.enabled {
            self.notarize.config_error = None;
            self.notarize_stop(cx);
            return;
        }
        let config = match NotaryConfig::from_settings(&settings, &Store::data_dir()) {
            Ok(c) => c,
            Err(e) => {
                self.notarize_stop(cx);
                self.notarize.config_error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        self.notarize.config_error = None;
        if self
            .notarize
            .notary
            .as_ref()
            .is_some_and(|n| *n.config() == config)
        {
            return;
        }
        self.notarize_stop(cx);
        let events = self.notarize.events.clone();
        let on_event = Arc::new(move |e: Event| {
            if let Ok(mut q) = events.lock() {
                q.push(e);
            }
        });
        match Notary::for_config(config, on_event) {
            Ok(n) => {
                self.notarize.notary = Some(Arc::new(n));
                self.notarize.status_at = None;
                self.notarize.resume_at = None;
                self.notarize_tick_loop(cx);
            }
            Err(e) => self.notarize.config_error = Some(e.to_string()),
        }
        cx.notify();
    }

    /// Stop the sidecar (in the background) and forget its state.
    fn notarize_stop(&mut self, cx: &mut Context<Self>) {
        self.notarize.generation += 1;
        self.notarize.status = None;
        self.notarize.status_error = None;
        self.notarize.status_busy = false;
        self.notarize.action = None;
        self.notarize.progress.clear();
        if let Some(old) = self.notarize.notary.take() {
            cx.background_executor()
                .spawn(async move { old.shutdown(Duration::from_secs(10)) })
                .detach();
        }
    }

    /// On quit: stop the sidecar now (blocking, briefly).
    pub fn notarize_quit(&mut self) {
        if let Some(n) = self.notarize.notary.take() {
            n.shutdown(Duration::from_secs(3));
        }
    }

    /// Once a second while a notary exists: apply notifications, refresh
    /// the status now and then, resume unfinished rows.
    fn notarize_tick_loop(&mut self, cx: &mut Context<Self>) {
        if self.notarize.ticking {
            return;
        }
        self.notarize.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                let keep = this
                    .update(cx, |this, cx| {
                        if this.notarize.notary.is_none() {
                            this.notarize.ticking = false;
                            return false;
                        }
                        this.notarize_tick(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    fn notarize_tick(&mut self, cx: &mut Context<Self>) {
        self.notarize_drain_events(cx);
        let now = Instant::now();
        if self.notarize.status_at.is_none_or(|t| now >= t) {
            self.notarize_refresh_status(cx);
        }
        if self.notarize.resume_at.is_none_or(|t| now >= t) {
            self.notarize.resume_at = Some(now + RESUME_EVERY);
            self.notarize_resume(cx);
        }
    }

    fn notarize_drain_events(&mut self, cx: &mut Context<Self>) {
        let events: Vec<Event> = match self.notarize.events.lock() {
            Ok(mut q) => std::mem::take(&mut *q),
            Err(_) => return,
        };
        for event in events {
            match event {
                Event::Submitted(s) => match notarize::record_submitted(&mut self.store, &s) {
                    Ok(_) => cx.notify(),
                    Err(e) => log::error!("notarize: recording a submitted transaction: {e:#}"),
                },
                Event::Progress { commitment, step } => {
                    let progress = &mut self.notarize.progress;
                    progress.retain(|(c, _)| *c != commitment);
                    progress.push((commitment, step));
                    cx.notify();
                }
            }
        }
    }

    /// `Some(step)` while row `id` is being sent (`Some(None)`: no step yet).
    fn notarize_busy_step(&self, n: &Notarization) -> Option<Option<Step>> {
        self.notarize.busy.contains(&n.id).then(|| {
            self.notarize
                .progress
                .iter()
                .find(|(c, _)| *c == n.commitment)
                .map(|(_, step)| *step)
        })
    }

    /// The running backend, if Notarize is on.
    fn notarize_backend(&self) -> Option<NotaryBackend> {
        self.notarize.notary.as_ref().map(|n| n.kind())
    }

    /// Run `work` on the background executor, then `done` on the UI thread
    /// unless the notary was replaced meanwhile.
    fn notarize_bg<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static,
    ) {
        let generation = self.notarize.generation;
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.notarize.generation == generation {
                    done(this, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn notarize_refresh_status(&mut self, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return;
        };
        if self.notarize.status_busy {
            return;
        }
        self.notarize.status_busy = true;
        self.notarize.status_at = Some(Instant::now() + STATUS_EVERY);
        self.notarize_bg(
            cx,
            move || notary.status(),
            |this, result, _| {
                this.notarize.status_busy = false;
                match result {
                    Ok(s) => {
                        // Check again soon while the wallet catches up.
                        if !s.synced {
                            this.notarize.status_at = Some(Instant::now() + Duration::from_secs(3));
                        }
                        this.notarize.status = Some(s);
                        this.notarize.status_error = None;
                    }
                    Err(e) => {
                        // Waiting on a backoff: check again when it ends.
                        if let NotaryError::Backoff { retry_in, .. } = &e {
                            this.notarize.status_at =
                                Some(Instant::now() + (*retry_in).max(Duration::from_secs(1)));
                        }
                        this.notarize.status_error = Some(e.to_string());
                    }
                }
            },
        );
    }

    /// Why notarizing isn't possible right now, if it isn't.
    pub fn notarize_blocker(&self, cx: &gpui::App) -> Option<String> {
        if !cx.global::<Settings>().notarize.enabled {
            return Some("Turn on Notarize in Preferences → Accounts → Midnight".into());
        }
        if let Some(e) = &self.notarize.config_error {
            return Some(e.clone());
        }
        let notary = self.notarize.notary.as_ref()?;
        match (&self.notarize.status, &self.notarize.status_error) {
            (Some(s), _) => s
                .not_ready_reason(notary.config().contract_address.is_some())
                .map(|r| {
                    let mut r = r.to_string();
                    if let Some(first) = r.get_mut(..1) {
                        first.make_ascii_uppercase();
                    }
                    r
                }),
            (None, Some(e)) => Some(e.clone()),
            (None, None) => Some("Checking the wallet…".into()),
        }
    }

    /// Unfinished rows: look up those with a transaction, send the others
    /// again (only while the wallet is ready, so a restart doesn't turn
    /// them into failures).
    fn notarize_resume(&mut self, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return;
        };
        let config = notary.config().clone();
        let ready = self.notarize_blocker(cx).is_none();
        for step in notarize::resume_plan(&self.store, &config, &self.notarize.busy) {
            match step {
                ResumeStep::Lookup {
                    id,
                    tx_hash,
                    commitment,
                } => {
                    let Some(contract) = config.contract_address.clone() else {
                        continue;
                    };
                    let endpoint = match config.indexer() {
                        Ok(e) => e,
                        Err(e) => {
                            log::warn!("notarize: {e}");
                            continue;
                        }
                    };
                    self.notarize.busy.push(id);
                    self.notarize_bg(
                        cx,
                        move || notarize::lookup(&endpoint, &contract, &tx_hash, &commitment),
                        move |this, result, cx| {
                            this.notarize.busy.retain(|b| *b != id);
                            match result {
                                Ok(Some(tx)) => {
                                    if let Err(e) =
                                        notarize::record_lookup(&mut this.store, id, &tx)
                                    {
                                        this.show_error(e, cx);
                                    } else {
                                        this.notarize_done_toast(id, cx);
                                    }
                                }
                                Ok(None) => {}
                                Err(e) => log::warn!("notarize: lookup failed: {e:#}"),
                            }
                        },
                    );
                }
                ResumeStep::Resubmit { id, commitment } if ready => {
                    self.notarize_submit(id, commitment, cx);
                }
                ResumeStep::Resubmit { .. } => {}
            }
        }
    }

    // ----- notarizing -------------------------------------------------------

    /// Store a new notarization of `target` and send it.
    pub fn notarize_start(&mut self, target: Target, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return self.show_error(anyhow::anyhow!(NotaryError::Disabled), cx);
        };
        match notarize::prepare(&mut self.store, target, notary.config()) {
            Ok(p) => {
                let title = self
                    .store
                    .notarization(p.id)
                    .and_then(|n| notary::snapshot_title(&n.snapshot))
                    .unwrap_or_default();
                self.show_message(
                    format!("Notarizing “{title}”… This usually takes under a minute."),
                    cx,
                );
                self.notarize_submit(p.id, p.commitment, cx);
            }
            Err(e) => self.show_error(e, cx),
        }
    }

    pub(crate) fn notarize_submit(&mut self, id: Id, commitment: [u8; 32], cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return;
        };
        if self.notarize.busy.contains(&id) {
            return;
        }
        self.notarize.busy.push(id);
        cx.notify();
        self.notarize_bg(
            cx,
            move || notary.notarize(&commitment),
            move |this, outcome, cx| {
                this.notarize.busy.retain(|b| *b != id);
                // The submitted event arrives before the answer.
                this.notarize_drain_events(cx);
                this.notarize.progress.retain(|(c, _)| *c != commitment);
                match notarize::record_outcome(&mut this.store, id, &outcome) {
                    Ok(Recorded::Confirmed { .. }) => this.notarize_done_toast(id, cx),
                    Ok(Recorded::AwaitingLookup) => this.show_message(
                        "The transaction was sent; Metis will confirm it once it's in a block.",
                        cx,
                    ),
                    Ok(Recorded::Failed(why)) => this.show_error(anyhow::anyhow!(why), cx),
                    Err(e) => this.show_error(e, cx),
                }
                this.notarize.status_at = None;
            },
        );
    }

    fn notarize_done_toast(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(n) = self.store.notarization(id) else {
            return;
        };
        let title = notary::snapshot_title(&n.snapshot).unwrap_or_default();
        let when = n.block_time_ms.map(local_block_time).unwrap_or_default();
        let block = n
            .block_height
            .map(|h| format!(" (block {h})"))
            .unwrap_or_default();
        self.show_message(format!("Notarized “{title}” · {when}{block}"), cx);
    }

    /// Send a failed notarization again (same snapshot and commitment).
    pub fn notarize_retry(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(commitment) = self.store.notarization(id).map(|n| n.commitment) else {
            return;
        };
        if let Err(e) = notarize::reset_for_retry(&mut self.store, id) {
            return self.show_error(e, cx);
        }
        self.notarize_submit(id, commitment, cx);
    }

    /// Ask where to save the proof file, then write it. Without a file
    /// dialog (no portal), it goes next to the backups.
    pub fn notarize_export(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(n) = self.store.notarization(id) else {
            return;
        };
        let json = match serde_json::to_vec_pretty(&notary::export_proof(n)) {
            Ok(j) => j,
            Err(e) => return self.show_error(e.into(), cx),
        };
        let name = proof_file_name(n);
        self.save_proof_file(json, name, cx);
    }

    /// Ask where to save a proof file (suggesting `name`), then write it.
    /// Without a file dialog (no portal), it goes next to the backups.
    pub(crate) fn save_proof_file(&mut self, json: Vec<u8>, name: String, cx: &mut Context<Self>) {
        let fallback_dir = Self::backup_dir(cx).join("proofs");
        let dir = dirs::document_dir().unwrap_or_else(|| fallback_dir.clone());
        let receiver = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let path = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                Ok(Ok(None)) => return, // cancelled
                _ => None,
            };
            let path = path.unwrap_or_else(|| fallback_dir.join(&name));
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, &json));
            let _ = this.update(cx, |this, cx| match written {
                Ok(()) => this.show_message(format!("Proof saved to {}", path.display()), cx),
                Err(e) => this.show_error(anyhow::anyhow!("writing {}: {e}", path.display()), cx),
            });
        })
        .detach();
    }

    // ----- wallet actions ---------------------------------------------------

    fn notarize_get_funds(&mut self, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return;
        };
        self.notarize.action = Some("Asking for the address…");
        self.notarize_bg(
            cx,
            move || notary.funding_info(),
            |this, result, cx| {
                this.notarize.action = None;
                match result {
                    Ok(info) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(info.address.clone()));
                        match info.faucet_url {
                            Some(url) => {
                                cx.open_url(&url);
                                this.show_message(
                                    "Address copied. Paste it on the faucet page to get tNIGHT, then Register for DUST.",
                                    cx,
                                );
                            }
                            None => this.show_message(
                                "Address copied. This network has no faucet: send tNIGHT to it yourself \
                                 (on a local devnet, midnight/devnet/fund-wallets.sh).",
                                cx,
                            ),
                        }
                    }
                    Err(e) => this.show_error(anyhow::anyhow!(e), cx),
                }
            },
        );
    }

    fn notarize_register_dust(&mut self, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return;
        };
        self.notarize.action = Some("Registering for DUST…");
        self.show_message("Registering for DUST… This can take a few minutes.", cx);
        self.notarize_bg(
            cx,
            move || notary.register_dust(),
            |this, result, cx| {
                this.notarize.action = None;
                this.notarize.status_at = None;
                match result {
                    Ok(0) => this
                        .show_message("Nothing to register: all NIGHT already generates DUST.", cx),
                    Ok(n) => this.show_message(
                        format!(
                            "Registered {n} NIGHT output(s). DUST builds up over the next minutes."
                        ),
                        cx,
                    ),
                    Err(e) => this.show_error(anyhow::anyhow!(e), cx),
                }
            },
        );
    }

    /// Deploy a notary contract (local devnet only) and set it as this
    /// network's contract.
    fn notarize_deploy(&mut self, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return;
        };
        self.notarize.action = Some("Deploying…");
        self.show_message(
            "Deploying a notary contract… This takes about a minute.",
            cx,
        );
        self.notarize_bg(
            cx,
            move || notary.deploy(false),
            |this, result, cx| {
                this.notarize.action = None;
                match result {
                    Ok(address) => {
                        let mut settings = cx.global::<Settings>().clone();
                        settings.notarize.current_mut().contract_address = Some(address.clone());
                        settings.save();
                        cx.set_global(settings);
                        this.notarize.reload_inputs = true;
                        this.notarize_sync(cx);
                        this.show_message(
                            format!("Deployed notary contract {address}. It's now this network's contract."),
                            cx,
                        );
                    }
                    Err(e) => this.show_error(anyhow::anyhow!(e), cx),
                }
            },
        );
    }

    fn notarize_reveal_phrase(&mut self, cx: &mut Context<Self>) {
        let network = cx.global::<Settings>().notarize.network;
        let notary = self.notarize.notary.clone();
        self.notarize_bg(
            cx,
            move || -> Result<Option<Seed>, NotaryError> {
                match notary {
                    Some(n) => n.seed().map(Some),
                    // Off: show an existing seed, never make one.
                    None => Ok(seed::store_for(network.id())?.load()?),
                }
            },
            |this, result, cx| match result {
                Ok(Some(seed)) => this.notarize.phrase = Some(seed.phrase()),
                Ok(None) => this.show_message(
                    "There is no Notarize wallet yet: it's made when you turn Notarize on.",
                    cx,
                ),
                Err(e) => this.show_error(anyhow::anyhow!(e), cx),
            },
        );
    }

    fn notarize_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.notarize.inputs.restore.read(cx).value().to_string();
        let seed = match Seed::from_phrase(&text) {
            Ok(s) => s,
            Err(e) => return self.show_error(anyhow::anyhow!(e), cx),
        };
        let Some(notary) = self.notarize.notary.clone() else {
            return self.show_error(anyhow::anyhow!(NotaryError::Disabled), cx);
        };
        self.notarize
            .inputs
            .restore
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.modal = Some(Modal::Preferences(PrefPage::Midnight));
        self.notarize_bg(
            cx,
            move || notary.replace_seed(&seed),
            |this, result, cx| match result {
                Ok(()) => {
                    this.notarize.status = None;
                    this.notarize.status_at = None;
                    this.show_message("Wallet restored from the recovery phrase.", cx);
                }
                Err(e) => this.show_error(anyhow::anyhow!(e), cx),
            },
        );
    }

    /// Fill the Advanced inputs from the settings (when the page opens).
    pub fn notarize_load_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = cx.global::<Settings>().notarize.clone();
        let cur = s.current();
        let set = |e: &Entity<InputState>,
                   v: Option<String>,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            e.update(cx, |i, cx| i.set_value(v.unwrap_or_default(), window, cx));
        };
        let inputs = &self.notarize.inputs;
        let (contract, node, indexer, proof, bf) = (
            inputs.contract.clone(),
            inputs.node.clone(),
            inputs.indexer.clone(),
            inputs.proof_server.clone(),
            inputs.blockfrost.clone(),
        );
        set(&contract, cur.contract_address, window, cx);
        set(&node, cur.node_url, window, cx);
        set(&indexer, cur.indexer_url, window, cx);
        set(&proof, cur.proof_server_url, window, cx);
        set(&bf, s.blockfrost_token, window, cx);
    }

    fn notarize_apply_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = |e: &Entity<InputState>, cx: &Context<Self>| {
            let v = e.read(cx).value().trim().to_string();
            (!v.is_empty()).then_some(v)
        };
        let inputs = &self.notarize.inputs;
        let contract = read(&inputs.contract, cx);
        if let Some(c) = &contract
            && let Err(e) = notarize::normalize_contract(c)
        {
            return self.show_error(anyhow::anyhow!(e), cx);
        }
        let (node, indexer, proof, bf) = (
            read(&inputs.node, cx),
            read(&inputs.indexer, cx),
            read(&inputs.proof_server, cx),
            read(&inputs.blockfrost, cx),
        );
        self.update_settings(window, cx, |s| {
            let n = &mut s.notarize;
            n.blockfrost_token = bf;
            let cur = n.current_mut();
            cur.contract_address = contract;
            cur.node_url = node;
            cur.indexer_url = indexer;
            cur.proof_server_url = proof;
        });
        self.notarize_sync(cx);
        self.show_message("Notarize settings saved.", cx);
    }

    // ----- Preferences → Accounts → Midnight -------------------------------

    pub fn prefs_midnight(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().notarize.clone();
        let enabled = settings.enabled;
        let mut body = vec![];

        let enable = pref_row(
            "mn-enable",
            "Notarize",
            Some("Record a fingerprint of a task on Midnight to prove later that it existed. While off, Metis makes no network calls."),
            switch("mn-enable-switch", enabled, cx),
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            this.update_settings(window, cx, |s| s.notarize.enabled = !enabled);
            this.notarize_sync(cx);
        }))
        .into_any_element();
        let network = settings.network;
        let network_row = pref_row(
            "mn-network",
            "Network",
            Some("Test networks only; their tokens have no value"),
            crate::preferences::anchored_combo(&self.anchors, "mn-network", network.label(), cx),
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            let items = MidnightNetwork::ALL
                .into_iter()
                .map(|n| {
                    MenuItem::entry(n.label(), move |this, window, cx| {
                        this.update_settings(window, cx, |s| s.notarize.network = n);
                        this.notarize_load_inputs(window, cx);
                        this.notarize_sync(cx);
                    })
                    .checked(n == network)
                })
                .collect();
            this.open_menu_below("mn-network", true, items, window, cx);
        }))
        .into_any_element();
        body.push(
            group(Some("Notarize on Midnight"), vec![enable, network_row], cx).into_any_element(),
        );

        if enabled {
            body.push(self.midnight_status_group(cx));
            body.push(self.midnight_wallet_group(cx));
        }
        body.push(self.midnight_list_group(cx));
        if enabled {
            body.push(self.midnight_advanced_group(cx));
        }
        body.push(
            div()
                .px(px(4.))
                .text_xs()
                .text_color(t.text_muted)
                .child(
                    "Only a random-looking 32-byte fingerprint goes on-chain. The snapshot and its secret salt \
                     stay in your database (and its backups): without them nobody can tell what was notarized. \
                     The paying wallet address and the time are public.",
                )
                .into_any_element(),
        );
        body
    }

    fn midnight_status_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let mut rows = vec![];
        let value = |text: String, color: gpui::Hsla| {
            div()
                .text_sm()
                .text_color(color)
                .max_w(px(240.))
                .truncate()
                .child(text)
        };
        if let Some(err) = &self.notarize.config_error {
            rows.push(
                pref_row("mn-config", "Settings", Some(err.as_str()), div(), cx)
                    .text_color(t.danger)
                    .into_any_element(),
            );
            return group(Some("Status"), rows, cx).into_any_element();
        }
        let phase = self.notarize.notary.as_ref().map(|n| n.phase());
        let backend = self.notarize_backend();
        let native = backend == Some(NotaryBackend::Native);
        let (phase_text, phase_color, retry) = match &phase {
            None | Some(Phase::Stopped) => ("Stopped".to_string(), t.text_muted, false),
            Some(Phase::Idle) | Some(Phase::Starting) => {
                ("Starting…".to_string(), t.text_muted, false)
            }
            Some(Phase::Ready(_)) if native => ("Ready".to_string(), t.text, false),
            Some(Phase::Ready(_)) => ("Running".to_string(), t.text, false),
            Some(Phase::Waiting { retry_in, .. }) => (
                format!("Restarting in {} s", retry_in.as_secs().max(1)),
                t.danger,
                true,
            ),
            Some(Phase::Failed(_)) => ("Stopped after an error".to_string(), t.danger, true),
        };
        let error = match &phase {
            Some(Phase::Waiting { error, .. }) | Some(Phase::Failed(error)) => {
                Some(error.to_string())
            }
            _ => self.notarize.status_error.clone(),
        };
        let mut sidecar_suffix = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(value(phase_text, phase_color));
        if retry {
            sidecar_suffix = sidecar_suffix.child(
                Button::new("mn-retry")
                    .label("Try Again")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(n) = &this.notarize.notary {
                            n.retry_now();
                        }
                        this.notarize.status_at = None;
                        this.notarize_refresh_status(cx);
                    })),
            );
        }
        let (engine_title, engine_note) = if native {
            (
                "Notarize engine",
                "Built in: proves on this computer, no proof server needed",
            )
        } else {
            (
                "Sidecar",
                "Developer option: Node sidecar and a proof server",
            )
        };
        rows.push(
            pref_row(
                "mn-sidecar",
                engine_title,
                Some(error.as_deref().unwrap_or(engine_note)),
                sidecar_suffix,
                cx,
            )
            .into_any_element(),
        );
        if let Some(s) = self.notarize.status.clone() {
            // The native backend has no proof server: no row for it.
            if let Some(running) = s.proof_server {
                rows.push(
                    pref_row(
                        "mn-proof",
                        "Proof server",
                        (!running).then_some(
                            "Not running. Start it with Docker; see \"Notarize\" in the README.",
                        ),
                        value(
                            if running { "Running" } else { "Not running" }.into(),
                            if running { t.text } else { t.danger },
                        ),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            rows.push(
                pref_row(
                    "mn-sync",
                    "Wallet",
                    None,
                    value(
                        if s.synced { "Synced" } else { "Syncing…" }.into(),
                        t.text_muted,
                    ),
                    cx,
                )
                .into_any_element(),
            );
            let address = s.address.clone();
            rows.push(
                pref_row(
                    "mn-address",
                    "Address",
                    Some(short_address(&s.address).as_str()),
                    ui::icon_button("mn-copy-address", "copy", cx)
                        .tooltip(|w, cx| crate::sidebar::tooltip("Copy address", w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                            this.show_message("Address copied", cx);
                        })),
                    cx,
                )
                .into_any_element(),
            );
            let (balance, balance_note) = match s.night {
                Some(night) => (
                    format!(
                        "{} tNIGHT · {} DUST",
                        format_amount(night, 6),
                        format_amount(s.dust, 15)
                    ),
                    None,
                ),
                None => (format!("{} DUST", format_amount(s.dust, 15)), None),
            };
            rows.push(
                pref_row(
                    "mn-balance",
                    "Balance",
                    balance_note,
                    value(balance, t.text),
                    cx,
                )
                .into_any_element(),
            );
        }
        let refresh = Button::new("mn-refresh")
            .label(if self.notarize.status_busy {
                "Checking…"
            } else {
                "Refresh"
            })
            .small()
            .ghost()
            .disabled(self.notarize.status_busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.notarize.status_at = None;
                this.notarize_refresh_status(cx);
            }));
        titled_group("Status", Some(refresh.into_any_element()), rows, cx)
    }

    fn midnight_wallet_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.notarize.status.clone();
        let busy = self.notarize.action.is_some();
        let unregistered = status.as_ref().map_or(0, |s| s.unregistered_night_utxos);
        let funds = pref_row(
            "mn-funds",
            "Get Test Funds",
            Some("Copies the address and opens the network's faucet"),
            Button::new("mn-funds-button")
                .label("Get tNIGHT")
                .small()
                .outline()
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.notarize_get_funds(cx))),
            cx,
        )
        .into_any_element();
        let dust_subtitle = match &status {
            Some(s) if s.unregistered_night_utxos > 0 => format!(
                "{} NIGHT output(s) don't generate DUST yet. DUST pays the fees.",
                s.unregistered_night_utxos
            ),
            Some(s) if s.night.is_some_and(|n| n > 0) => {
                "All NIGHT generates DUST, which pays the fees.".into()
            }
            _ => "DUST pays the fees; it's generated by registered NIGHT.".into(),
        };
        let dust = pref_row(
            "mn-dust",
            "Register for DUST",
            Some(dust_subtitle.as_str()),
            Button::new("mn-dust-button")
                .label(self.notarize.action.unwrap_or("Register"))
                .small()
                .outline()
                .disabled(busy || unregistered == 0)
                .on_click(cx.listener(|this, _, _, cx| this.notarize_register_dust(cx))),
            cx,
        )
        .into_any_element();
        let phrase = nav_like_row(
            "mn-phrase",
            "Recovery Phrase",
            "Show the 24 words that restore this wallet in Metis",
            cx,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.notarize.phrase = None;
            this.open_modal(Modal::RecoveryPhrase, window, cx)
        }))
        .into_any_element();
        let restore = nav_like_row(
            "mn-restore",
            "Restore From Phrase",
            "Replace this wallet with one from its recovery phrase",
            cx,
        )
        .on_click(
            cx.listener(|this, _, window, cx| this.open_modal(Modal::RestorePhrase, window, cx)),
        )
        .into_any_element();
        group(Some("Wallet"), vec![funds, dust, phrase, restore], cx).into_any_element()
    }

    fn midnight_list_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let mut list: Vec<Notarization> = self.store.notarizations.clone();
        list.reverse();
        let total = list.len();
        let rows: Vec<AnyElement> = if list.is_empty() {
            vec![
                div()
                    .px(px(12.))
                    .py(px(12.))
                    .text_sm()
                    .text_color(t.text_muted)
                    .child("No notarizations yet. Use Notarize… in a task's menu.")
                    .into_any_element(),
            ]
        } else {
            list.iter()
                .take(50)
                .map(|n| {
                    let id = n.id;
                    let step = self.notarize_busy_step(n);
                    let busy = step.is_some();
                    let title =
                        notary::snapshot_title(&n.snapshot).unwrap_or_else(|| "Untitled".into());
                    let kind = if n.project_id.is_some()
                        || n.snapshot.starts_with(br#"{"kind":"project""#)
                    {
                        "Project"
                    } else {
                        "Task"
                    };
                    let subtitle = format!("{kind} · {} · {}", n.network, status_text(n, step));
                    let mut actions = div().flex().items_center().gap(px(4.));
                    if n.status == NotarizationStatus::Confirmed {
                        actions = actions.child(
                            Button::new(("mn-export", id as u64))
                                .label("Export Proof…")
                                .small()
                                .ghost()
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.notarize_export(id, cx)),
                                ),
                        );
                    }
                    if n.status == NotarizationStatus::Failed && !busy {
                        actions = actions.child(
                            Button::new(("mn-retry-row", id as u64))
                                .label("Retry")
                                .small()
                                .ghost()
                                .disabled(self.notarize.notary.is_none())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.notarize_retry(id, cx)),
                                ),
                        );
                    }
                    pref_row(
                        SharedString::from(format!("mn-row-{id}")),
                        title,
                        Some(subtitle.as_str()),
                        actions,
                        cx,
                    )
                    .into_any_element()
                })
                .collect()
        };
        let heading = if total > 50 {
            format!("Notarizations (latest 50 of {total})")
        } else {
            "Notarizations".to_string()
        };
        titled_group_owned(heading, None, rows, cx)
    }

    fn midnight_advanced_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let preprod = cx.global::<Settings>().notarize.network == MidnightNetwork::Preprod;
        let native = self.notarize_backend() == Some(NotaryBackend::Native);
        let field = |label: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(12.))
                .py(px(8.))
                .child(div().text_xs().text_color(t.text_muted).child(label))
                .child(Input::new(input).small())
                .into_any_element()
        };
        let inputs = &self.notarize.inputs;
        let mut rows = vec![
            field("Notary contract address", &inputs.contract),
            field("Node (WebSocket RPC)", &inputs.node),
            field("Indexer (GraphQL)", &inputs.indexer),
        ];
        // Kept in the settings either way; only the sidecar uses it.
        if !native {
            rows.push(field("Proof server", &inputs.proof_server));
        }
        if preprod {
            rows.push(field("Blockfrost project token", &inputs.blockfrost));
        }
        // Local devnet only: on public networks a contract is permanent and
        // Metis uses a shared one (the command line has a flag for it).
        let devnet = cx.global::<Settings>().notarize.network == MidnightNetwork::Undeployed;
        if devnet && self.notarize.notary.is_some() {
            let busy = self.notarize.action.is_some();
            rows.push(
                pref_row(
                    "mn-deploy",
                    "Deploy a Notary Contract",
                    Some(
                        "Local devnet: deploys one from this wallet (pays DUST) and sets it above",
                    ),
                    Button::new("mn-deploy-button")
                        .label(self.notarize.action.unwrap_or("Deploy"))
                        .small()
                        .outline()
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.notarize_deploy(cx))),
                    cx,
                )
                .into_any_element(),
            );
        }
        rows.push(
            div()
                .flex()
                .justify_end()
                .px(px(12.))
                .py(px(8.))
                .child(
                    Button::new("mn-apply")
                        .label("Save")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.notarize_apply_inputs(window, cx)
                        })),
                )
                .into_any_element(),
        );
        group(Some("Advanced (this network)"), rows, cx).into_any_element()
    }

    // ----- dialogs ----------------------------------------------------------

    /// The Notarize… confirmation: what gets frozen, what is published, how
    /// long it takes. Disabled with the reason when not ready.
    pub fn render_notarize_dialog(&mut self, target: Target, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let blocker = self.notarize_blocker(cx);
        let network = cx.global::<Settings>().notarize.network;
        let (heading, what, previous) = match target {
            Target::Task(id) => {
                let Some(item) = self.store.item(id) else {
                    return div().into_any_element();
                };
                let subtasks = count_subtasks(&self.store, id);
                let attachments = self.store.attachments_of(id).len();
                let mut parts = vec!["title, description, dates, priority, labels".to_string()];
                if subtasks > 0 {
                    parts.push(format!("{subtasks} sub-task(s)"));
                }
                if attachments > 0 {
                    parts.push(format!("{attachments} attachment name(s)"));
                }
                (
                    "Notarize Task",
                    format!("“{}”: {}", item.content, parts.join(", ")),
                    self.store
                        .notarizations_of_item(id)
                        .last()
                        .map(|n| (*n).clone()),
                )
            }
            Target::Project(id) => {
                let Some(project) = self.store.project(id) else {
                    return div().into_any_element();
                };
                let tasks = self
                    .store
                    .items
                    .iter()
                    .filter(|i| i.project_id == id)
                    .count();
                let sections = self.store.sections_of(id).len();
                (
                    "Notarize Project",
                    format!(
                        "“{}”: name, description, {sections} section(s) and {tasks} task(s), completed ones included",
                        project.name
                    ),
                    self.store
                        .notarizations_of_project(id)
                        .last()
                        .map(|n| (*n).clone()),
                )
            }
        };
        let line = |icon_name: &'static str, title: &str, body: String| {
            div()
                .flex()
                .gap(px(10.))
                .child(icon(icon_name, px(16.), t.accent))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .child(title.to_string()),
                        )
                        .child(div().text_xs().text_color(t.text_muted).child(body)),
                )
        };
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(16.))
            .pb(px(4.))
            .child(line("stamp", "What gets frozen", format!("A snapshot of {what}, as it is now.")))
            .child(line(
                "shield-check",
                "Only a fingerprint is published",
                "A random-looking 32-byte value goes on Midnight. The snapshot and its secret salt stay on this computer. The time and the paying wallet's address are public."
                    .into(),
            ))
            .child(line(
                "clock",
                "Usually under a minute",
                format!(
                    "{}, then one block on Midnight {}. A small fee in DUST is paid from your Metis wallet.",
                    if self.notarize_backend() == Some(NotaryBackend::Native) {
                        "Proving on this computer"
                    } else {
                        "Proving"
                    },
                    match network {
                        MidnightNetwork::Preview => "Preview",
                        MidnightNetwork::Preprod => "Preprod",
                        MidnightNetwork::Undeployed => "(local devnet)",
                    }
                ),
            ));
        if let Some(prev) = &previous {
            content = content.child(div().text_xs().text_color(t.text_muted).child(format!(
                "Already notarized before ({}). This makes a new, separate notarization.",
                status_text(prev, None)
            )));
        }
        if let Some(reason) = &blocker {
            content = content.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(t.danger.opacity(0.1))
                    .child(icon("triangle-alert", px(16.), t.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(t.text)
                            .child(format!("Not ready: {reason}")),
                    ),
            );
        }
        let ready = blocker.is_none();
        let mut buttons = div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
            Button::new("notarize-cancel")
                .label("Cancel")
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
        );
        if !ready {
            buttons = buttons.child(
                Button::new("notarize-settings")
                    .label("Midnight Settings")
                    .outline()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(Modal::Preferences(PrefPage::Midnight), window, cx)
                    })),
            );
        }
        buttons = buttons.child(
            Button::new("notarize-ok")
                .label("Notarize")
                .primary()
                .disabled(!ready)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_modal(window, cx);
                    this.notarize_start(target, cx);
                })),
        );
        self.dialog_frame("notarize-dialog", 480., cx)
            .child(self.dialog_header(heading, "notarize-close", cx))
            .child(content)
            .child(buttons)
            .into_any_element()
    }

    /// Recovery phrase: a warning first, the words after "Show".
    pub fn render_recovery_phrase(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let mut content = div().flex().flex_col().gap(px(12.)).px(px(16.));
        match self.notarize.phrase.clone() {
            None => {
                content = content.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(t.danger.opacity(0.1))
                        .child(icon("triangle-alert", px(16.), t.danger))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .child(div().font_weight(FontWeight::BOLD).child(
                                    "Anyone who sees these words controls the wallet that pays for notarizations.",
                                ))
                                .child(div().text_color(t.text_muted).child(
                                    "Write them down and keep them somewhere safe. Make sure nobody can see your screen. They restore the wallet in Metis (Restore From Phrase); they are not a Lace phrase.",
                                )),
                        ),
                );
            }
            Some(phrase) => {
                let words: Vec<AnyElement> = phrase
                    .split(' ')
                    .enumerate()
                    .map(|(i, w)| {
                        div()
                            .flex()
                            .gap(px(6.))
                            .w(px(130.))
                            .text_sm()
                            .child(
                                div()
                                    .w(px(20.))
                                    .text_color(t.text_muted)
                                    .child(format!("{}.", i + 1)),
                            )
                            .child(w.to_string())
                            .into_any_element()
                    })
                    .collect();
                content = content.child(
                    div()
                        .id("phrase-words")
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .p(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border_variant)
                        .bg(t.background)
                        .children(words),
                );
            }
        }
        let revealed = self.notarize.phrase.clone();
        let mut buttons = div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
            Button::new("phrase-close")
                .label("Done")
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.notarize.phrase = None;
                    this.modal = Some(Modal::Preferences(PrefPage::Midnight));
                    let _ = window;
                    cx.notify();
                })),
        );
        buttons = match revealed {
            None => buttons.child(
                Button::new("phrase-show")
                    .label("Show Phrase")
                    .danger()
                    .on_click(cx.listener(|this, _, _, cx| this.notarize_reveal_phrase(cx))),
            ),
            Some(phrase) => {
                buttons.child(Button::new("phrase-copy").label("Copy").outline().on_click(
                    cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(phrase.clone()));
                        this.show_message(
                            "Recovery phrase copied. Clear your clipboard once you've stored it.",
                            cx,
                        );
                    }),
                ))
            }
        };
        self.dialog_frame("recovery-phrase", 480., cx)
            .child(self.dialog_header("Recovery Phrase", "phrase-x", cx))
            .child(content)
            .child(buttons)
            .into_any_element()
    }

    pub fn render_restore_phrase(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(16.))
            .child(div().text_sm().child(
                "Enter the 24-word recovery phrase of a Metis Notarize wallet. It replaces the current wallet in the OS keyring.",
            ))
            .child(div().text_xs().text_color(t.danger).child(
                "Write down the current wallet's phrase first if it holds funds: it will be gone from this computer.",
            ))
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border)
                    .child(Input::new(&self.notarize.inputs.restore).appearance(false)),
            );
        let buttons = div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .p(px(16.))
            .child(
                Button::new("restore-phrase-cancel")
                    .label("Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modal = Some(Modal::Preferences(PrefPage::Midnight));
                        cx.notify();
                    })),
            )
            .child(
                Button::new("restore-phrase-ok")
                    .label("Replace Wallet")
                    .danger()
                    .disabled(self.notarize.notary.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.notarize_restore(window, cx))),
            );
        self.dialog_frame("restore-phrase", 480., cx)
            .child(self.dialog_header("Restore From Phrase", "restore-phrase-x", cx))
            .child(content)
            .child(buttons)
            .into_any_element()
    }

    // ----- menus, tile, status bar -----------------------------------------

    /// "Notarize…" for a task or project menu; `None` while Notarize is off.
    pub fn notarize_menu_entry(&self, target: Target, cx: &gpui::App) -> Option<MenuItem> {
        if !cx.global::<Settings>().notarize.enabled {
            return None;
        }
        let label = match target {
            Target::Task(_) => "Notarize…",
            Target::Project(_) => "Notarize Project…",
        };
        Some(
            MenuItem::entry(label, move |this, window, cx| {
                this.open_modal(Modal::Notarize(target), window, cx)
            })
            .icon("stamp", None)
            .disabled(self.notarize_blocker(cx)),
        )
    }

    /// What a task's list row and board card show: `Confirmed` once any of
    /// its notarizations is on-chain, else `InProgress` while one is being
    /// sent; nothing for tasks never notarized (or only failed attempts).
    pub fn notarized_mark(&self, id: Id) -> Option<NotarizedMark> {
        let all = self.store.notarizations_of_item(id);
        if all
            .iter()
            .any(|n| n.status == NotarizationStatus::Confirmed)
        {
            Some(NotarizedMark::Confirmed)
        } else if all.iter().any(|n| {
            self.notarize.busy.contains(&n.id)
                || matches!(
                    n.status,
                    NotarizationStatus::Pending | NotarizationStatus::Submitted
                )
        }) {
            Some(NotarizedMark::InProgress)
        } else {
            None
        }
    }

    /// The details panel's Notarized tile; `None` when Notarize is off and
    /// the task was never notarized.
    pub fn notarize_tile(&self, id: Id, cx: &mut Context<Self>) -> Option<AnyElement> {
        let enabled = cx.global::<Settings>().notarize.enabled;
        let all: Vec<Notarization> = self
            .store
            .notarizations_of_item(id)
            .into_iter()
            .cloned()
            .collect();
        if !enabled && all.is_empty() {
            return None;
        }
        let busy = all.iter().any(|n| {
            self.notarize.busy.contains(&n.id)
                || matches!(
                    n.status,
                    NotarizationStatus::Pending | NotarizationStatus::Submitted
                )
        });
        let confirmed: Vec<&Notarization> = all
            .iter()
            .filter(|n| n.status == NotarizationStatus::Confirmed)
            .collect();
        let value = if busy {
            "Pending…".to_string()
        } else if let Some(last) = confirmed.last() {
            let v = status_text(last, None);
            // Said first: the tile is narrow and truncates the end.
            if notary::changed_since(&self.store, last) == Some(true) {
                format!("Changed since {v}")
            } else {
                v
            }
        } else if let Some(failed) = all
            .last()
            .filter(|n| n.status == NotarizationStatus::Failed)
        {
            status_text(failed, None)
        } else {
            "Not notarized".to_string()
        };
        let exports: Vec<(Id, String)> = confirmed
            .iter()
            .rev()
            .map(|n| (n.id, status_text(n, None)))
            .collect();
        let tile = self
            .tile("tile-notarized", "stamp", "Notarized", value, cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                let mut items = vec![MenuItem::Header("Notarized".into())];
                for (nid, label) in exports.clone() {
                    items.push(
                        MenuItem::entry(
                            format!("Export Proof… ({label})"),
                            move |this, _, cx| this.notarize_export(nid, cx),
                        )
                        .icon("download", None),
                    );
                }
                if let Some(entry) = this.notarize_menu_entry(Target::Task(id), cx) {
                    if items.len() > 1 {
                        items.push(MenuItem::Separator);
                    }
                    items.push(entry);
                }
                items.push(
                    MenuItem::entry("All Notarizations", |this, window, cx| {
                        this.open_modal(Modal::Preferences(PrefPage::Midnight), window, cx)
                    })
                    .icon("list", None),
                );
                this.open_menu_below("tile-notarized", true, items, window, cx);
            }));
        Some(tile.into_any_element())
    }

    /// Status bar item while something is being notarized.
    pub fn notarize_status_item(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme(cx).clone();
        let pending: Vec<&Notarization> = self
            .store
            .notarizations
            .iter()
            .filter(|n| {
                self.notarize.busy.contains(&n.id)
                    || matches!(
                        n.status,
                        NotarizationStatus::Pending | NotarizationStatus::Submitted
                    )
            })
            .collect();
        if pending.is_empty() {
            return None;
        }
        // The step of the one being sent, if the backend reports steps.
        let tip: SharedString = pending
            .iter()
            .find_map(|n| self.notarize_busy_step(n).flatten())
            .map_or("Waiting for Midnight to record it", Step::label)
            .into();
        let pending = pending.len();
        Some(
            div()
                .id("sb-notarize")
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(20.))
                .px(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(t.element_hover))
                .text_color(t.accent)
                .child(icon("loader-circle", px(12.), t.accent))
                .child(if pending == 1 {
                    "Notarizing…".to_string()
                } else {
                    format!("Notarizing {pending}…")
                })
                .tooltip(move |w, cx| crate::sidebar::tooltip(&tip, w, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_modal(Modal::Preferences(PrefPage::Midnight), window, cx)
                }))
                .into_any_element(),
        )
    }
}

/// Sub-tasks at any depth.
fn count_subtasks(store: &Store, id: Id) -> usize {
    store
        .children(id)
        .into_iter()
        .map(|c| 1 + count_subtasks(store, c.id))
        .sum()
}

/// A row that opens something (chevron at the end).
fn nav_like_row(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let t = theme(cx).clone();
    pref_row(
        id,
        title,
        Some(subtitle),
        icon("chevron-right", px(16.), t.text_muted),
        cx,
    )
    .cursor_pointer()
    .hover(|s| s.bg(t.element_hover))
}

/// A group whose heading has something on the right (a button).
fn titled_group(
    title: &'static str,
    trailing: Option<AnyElement>,
    rows: Vec<AnyElement>,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    titled_group_owned(title.to_string(), trailing, rows, cx)
}

fn titled_group_owned(
    title: String,
    trailing: Option<AnyElement>,
    rows: Vec<AnyElement>,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = theme(cx).clone();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .px(px(4.))
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(t.text)
                        .child(title),
                )
                .children(trailing),
        )
        .child(group(None, rows, cx))
        .into_any_element()
}

/// See [`Workspace::notarized_mark`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotarizedMark {
    Confirmed,
    InProgress,
}

impl NotarizedMark {
    /// Text and colour of the mark.
    pub fn look(self, muted: gpui::Hsla) -> (&'static str, gpui::Hsla) {
        match self {
            NotarizedMark::Confirmed => ("Notarized", crate::theme::notarized_color()),
            NotarizedMark::InProgress => ("Notarizing…", muted),
        }
    }
}
