//! The core-owned background pipeline uses capture -> OCR -> lookup -> present
//! (ARCHITECTURE.md#workspace-and-seams).
//! It accepts `Trigger`s and sends `WorkerResult`s over plain mpsc channels.
//! The platform bin supplies the two seams and the wake callback.
//! The platform bin also drives its own event loop.

use crate::config::{SentenceMode, ProfileSession};
use crate::controller::{LookupOutcome, RequestId};
use crate::geom::{PhysPoint, PhysRect, ScanDisplay, ScanKind, ScanRect};
use crate::lookup::enabled::EnabledDictionary;
use crate::lookup::engine::LookupEngine;
use crate::lookup::model::Dictionary;
use crate::present::{self, DictInfo, OcrSurface, PresentConfig};
use crate::text::layout::{CaptureSize, Orientation, Resolved};
use crate::text::mask::CaptureMask;
use crate::text::sentence;
use crate::text::{OcrEngine, RegionCapture, SettingsSnapshot, TextSource};
use anyhow::{Context, Result};
use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

/// One hover contains the cursor position and the mask for its grab.
#[derive(Clone)]
pub struct Hover {
    pub at: PhysPoint,
    /// The popup that the platform cannot exclude from a grab.
    /// (ARCHITECTURE.md#capture-and-masking) `CaptureMask::NONE` applies to
    /// a frozen grab because that grab predates the popup. It also applies
    /// when the platform excludes the surface.
    pub mask: CaptureMask,
    pub session: ProfileSession,
}

/// One sentence probe for an Anki add.
///
/// This trigger is separate from [`Hover`]. It needs no hit scan or presentation.
/// It must survive newer hovers until the add can answer.
#[derive(Clone)]
pub struct SentenceProbe {
    pub anchor: PhysRect,
    pub orientation: Orientation,
    pub mask: CaptureMask,
    pub session: ProfileSession,
}

/// The Worker accepts lookups, state changes, and cache maintenance requests.
pub enum TriggerKind {
    Hover(Hover),
    Sentence(SentenceProbe),
    DrillDown { text: String, session: ProfileSession },
    Reload(Box<WorkerSettings>),
    /// A trigger press takes one full grab of the output that contains this
    /// point. The Worker reads each lookup from that grab until
    /// [`TriggerKind::Thaw`] (ARCHITECTURE.md#hover-cadence).
    /// The platform sends this again when the cursor crosses to another output
    /// while the user holds the trigger. This keeps the second monitor live.
    ///
    /// This variant returns no result because it stores state, not a lookup.
    /// If the grab fails, later lookups report the failure where the user
    /// can see it.
    Freeze(PhysPoint),
    /// A trigger release drops the frozen frame and restores live grabs.
    Thaw,
    /// This wake has no other data. The `serve` hook has a job, and the Worker
    /// waits on this channel (see [`ServeNudge`]).
    ///
    /// This variant returns no result and changes no state, so the Worker
    /// never reads its `id`.
    Serve,
    /// Reopen the dictionary, then clear lookup-derived OCR state.
    /// The reply carries fresh dictionary identities or a failure reason.
    CacheBust(mpsc::Sender<std::result::Result<Vec<DictInfo>, String>>),
    /// Drop the active dictionary handle so the database file can be replaced.
    ReleaseDict(mpsc::Sender<()>),
}

/// The settings that the Worker owns.
pub struct WorkerSettings {
    pub max_passes: u8,
    /// The capture scale for each platform. Windows uses 2 and Linux uses 1
    /// (ARCHITECTURE.md#ocr-engine).
    pub upscale: i32,
    pub prefer_vertical: bool,
    pub capture: CaptureSize,
    pub scan_alphanumeric: bool,
    pub discard_furigana: bool,
    pub show_lookup_log: bool,
    pub language: String,
    pub present_cfg: PresentConfig,
    pub scan_display: ScanDisplay,
    /// The rule that builds the Anki sentence field (upstream 0.9.x
    /// sentence capture).
    pub sentence_mode: SentenceMode,
    /// The user-drawn box that [`SentenceMode::Static`] reads.
    pub static_region: Option<PhysRect>,
    /// The bin refreshes this list after every edit.
    pub dicts: Vec<DictInfo>,
}

impl WorkerSettings {
    /// Return the OCR settings for the facade.
    /// A bin can use this value to check what it gives to `TextSource`.
    /// The Linux crate sets `upscale: 1` through this value.
    pub fn snapshot(&self) -> SettingsSnapshot {
        SettingsSnapshot {
            max_passes: self.max_passes,
            upscale: self.upscale,
            prefer_vertical: self.prefer_vertical,
            capture: self.capture,
            scan_alphanumeric: self.scan_alphanumeric,
            discard_furigana: self.discard_furigana,
        }
    }
}

/// One request sent to the Worker with a [`TriggerKind`] and request id.
pub struct Trigger {
    pub kind: TriggerKind,
    pub id: RequestId,
}

/// One result with its request id.
pub struct WorkerResult {
    pub id: RequestId,
    pub outcome: LookupOutcome,
}

/// A `reload` uses this callback to get a new view of the Dictionary file.
///
/// A rebuild creates a new file beside the database and renames it over the old
/// file. The Worker handle still reads the old inode. This callback opens the
/// new file so the Worker can use it.
/// An absent file is expected before the first dictionary import.
pub type ReopenDict = Box<dyn Fn() -> Result<Option<Box<dyn Dictionary>>>>;

pub type ServeHook = Box<dyn FnMut(&TextSource, Option<&ProfileSession>)>;
/// The bin creates these parts on the Worker thread.
///
/// This thread owns the parts because a backend can require a thread.
/// Examples include COM apartments and per-thread caches. The `open` closure
/// runs after the thread starts, so this value does not need `Send`.
pub struct WorkerParts {
    pub capture: Box<dyn RegionCapture>,
    pub ocr: Box<dyn OcrEngine>,
    pub dict: Option<Box<dyn Dictionary>>,
    /// The bin calls this callback after each reload when it supplies one.
    ///
    /// `None` applies when a rebuild replaces the whole process.
    /// A running bin supplies this callback when it must reopen the database.
    /// If this callback fails, keep the current handle. An old Dictionary still
    /// answers. A dropped Dictionary answers nothing.
    pub reopen_dict: Option<ReopenDict>,
    pub engine: LookupEngine,
    /// Run one-off jobs through the OCR facade between lookups.
    /// An OCR-to-clipboard job must use this thread because the engines are
    /// thread-affine.
    ///
    /// The Worker calls this once per wake, just before it waits on the trigger
    /// channel. It never uses a timer.
    /// The hook drains a queue that belongs to the bin. The Worker cannot see
    /// that queue. The producer must queue a job, then wake the Worker with
    /// [`ServeNudge`].
    /// The idle budget is 0 wakeups/s. A poll spends that budget on
    /// nothing. `None` has no cost.
    pub serve: Option<ServeHook>,
}

/// The pipeline handle sends triggers and receives results.
pub struct Worker {
    trigger_tx: mpsc::Sender<Trigger>,
    result_rx: mpsc::Receiver<WorkerResult>,
}

impl Worker {
    /// Start the Worker and wait for startup.
    ///
    /// `open` builds the platform parts on the Worker thread.
    /// The Worker calls `wake` after it queues each result.
    /// The bin event loop then knows to drain [`Worker::results`].
    /// Return the Dictionary identities that the Worker reads at startup.
    pub fn spawn(
        settings: WorkerSettings,
        open: impl FnOnce() -> Result<WorkerParts> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Result<(Worker, Vec<DictInfo>)> {
        let (trigger_tx, trigger_rx) = mpsc::channel::<Trigger>();
        let (result_tx, result_rx) = mpsc::channel::<WorkerResult>();
        let (startup_tx, startup_rx) = mpsc::channel::<Result<Vec<DictInfo>>>();

        // Do not join this thread. The bin exits while the thread waits in recv.
        thread::spawn(move || {
            worker_main(settings, open, wake, trigger_rx, result_tx, startup_tx);
        });

        let dicts: Vec<DictInfo> = startup_rx
            .recv()
            .context("worker thread ended before completing startup")??;

        Ok((Worker { trigger_tx, result_rx }, dicts))
    }

    /// Return the sender for triggers.
    pub fn trigger(&self) -> &mpsc::Sender<Trigger> {
        &self.trigger_tx
    }

    /// Return the receiver for results. The bin drains it after `wake`.
    pub fn results(&self) -> &mpsc::Receiver<WorkerResult> {
        &self.result_rx
    }

    /// Return a handle that wakes the Worker's `serve` hook.
    ///
    /// The handle is cheap to clone. The owner of a one-off OCR job holds one.
    pub fn serve_nudge(&self) -> ServeNudge {
        ServeNudge(self.trigger_tx.clone())
    }
}

/// Wake a Worker that has a `serve` job.
///
/// The Worker waits on its trigger channel. The job queue belongs to the bin.
/// Pixels in that queue do not wake the Worker. Queue the job first, then send
/// the nudge. The hook runs before the Worker waits again.
/// A nudge that a busy batch consumes still leaves a hook run.
#[derive(Clone)]
pub struct ServeNudge(mpsc::Sender<Trigger>);

impl ServeNudge {
    /// Wake the Worker.
    pub fn nudge(&self) {
        // If the Worker stopped, this call has no error to report.
        // The job result channel reports that state to the caller.
        let _ = self.0.send(Trigger { kind: TriggerKind::Serve, id: RequestId(0) });
    }

    /// Return a nudge for a caller that has no pipeline, such as a bin test.
    /// The caller can queue a job, but no Worker owns an engine to serve it.
    pub fn disconnected() -> Self {
        ServeNudge(mpsc::channel().0)
    }
}

/// Work that a drained batch completes before its newest lookup.
/// The state includes settings and trigger-mode freeze state.
///
/// Keep state changes and sentence probes in arrival order. A reload and a press change state.
/// A sentence probe must not be coalesced.
enum Pre {
    Reload(RequestId, WorkerSettings),
    Freeze(RequestId, PhysPoint),
    Thaw(RequestId),
    Sentence(RequestId, SentenceProbe),
    CacheBust(RequestId, mpsc::Sender<std::result::Result<Vec<DictInfo>, String>>),
    ReleaseDict(RequestId, mpsc::Sender<()>),
}

/// The newest lookup that a drained batch runs after its state changes.
enum Lookup {
    Hover(Box<Hover>),
    DrillDown { text: String, session: ProfileSession },
}

impl Lookup {
    /// The `kind=` value of the request log lines.
    fn name(&self) -> &'static str {
        match self {
            Lookup::Hover(_) => "hover",
            Lookup::DrillDown { .. } => "drill_down",
        }
    }
}

fn outcome_name(outcome: &LookupOutcome) -> &'static str {
    match outcome {
        LookupOutcome::Hide => "hide",
        LookupOutcome::Failed(_) => "failed",
        LookupOutcome::Ready { .. } => "ready",
        LookupOutcome::DrillDown(_) => "drill_down",
        LookupOutcome::Sentence(_) => "sentence",
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn log_request_start(id: RequestId, kind: &str) {
    eprintln!("chibipop: worker request=start id={} kind={kind}", id.0);
}

fn log_request_complete(id: RequestId, kind: &str, outcome: &LookupOutcome, started: Instant) {
    let elapsed_ms = elapsed_ms(started);
    match outcome {
        LookupOutcome::Ready { presentation, scan, matched, .. } => eprintln!(
            "chibipop: worker request=complete id={} kind={kind} outcome=ready scan_rects={} cards={} matched={} elapsed_ms={elapsed_ms:.3}",
            id.0,
            scan.len(),
            presentation.all_cards.len(),
            matched.is_some(),
        ),
        LookupOutcome::DrillDown(presentation) => eprintln!(
            "chibipop: worker request=complete id={} kind={kind} outcome=drill_down cards={} elapsed_ms={elapsed_ms:.3}",
            id.0,
            presentation.all_cards.len(),
        ),
        LookupOutcome::Sentence(text) => eprintln!(
            "chibipop: worker request=complete id={} kind={kind} outcome=sentence present={} elapsed_ms={elapsed_ms:.3}",
            id.0,
            text.is_some(),
        ),
        _ => eprintln!(
            "chibipop: worker request=complete id={} kind={kind} outcome={} elapsed_ms={elapsed_ms:.3}",
            id.0,
            outcome_name(outcome),
        ),
    }
}

fn log_state_complete(id: RequestId, kind: &str, outcome: &str, started: Instant) {
    let elapsed_ms = elapsed_ms(started);
    eprintln!(
        "chibipop: worker request=complete id={} kind={kind} outcome={outcome} elapsed_ms={elapsed_ms:.3}",
        id.0,
    );
}

/// Keep the newest lookup, every state change, and every sentence probe.
///
/// State changes and sentence probes remain in arrival order. Lookups coalesce
/// because only the newest lookup is useful.
fn drain(
    first: Trigger,
    rx: &mpsc::Receiver<Trigger>,
) -> (Option<(RequestId, Lookup)>, Vec<Pre>) {
    let mut pre = Vec::new();
    let mut lookup = None;
    let mut take = |t: Trigger| match t.kind {
        TriggerKind::Reload(s) => pre.push(Pre::Reload(t.id, *s)),
        TriggerKind::Freeze(at) => pre.push(Pre::Freeze(t.id, at)),
        TriggerKind::Thaw => pre.push(Pre::Thaw(t.id)),
        TriggerKind::Sentence(probe) => pre.push(Pre::Sentence(t.id, probe)),
        TriggerKind::CacheBust(reply) => pre.push(Pre::CacheBust(t.id, reply)),
        TriggerKind::ReleaseDict(reply) => pre.push(Pre::ReleaseDict(t.id, reply)),
        TriggerKind::Hover(h) => lookup = Some((t.id, Lookup::Hover(Box::new(h)))),
        TriggerKind::DrillDown { text, session } => {
            lookup = Some((t.id, Lookup::DrillDown { text, session }))
        }
        // The wake already arrived.
        TriggerKind::Serve => {}
    };
    take(first);
    while let Ok(next) = rx.try_recv() {
        take(next);
    }
    (lookup, pre)
}

/// Request-owned settings for one retained profile.
#[derive(Clone)]
struct ProfileRequestSettings {
    session: ProfileSession,
    snapshot: SettingsSnapshot,
    language: String,
    scan_display: ScanDisplay,
    sentence_mode: SentenceMode,
    static_region: Option<PhysRect>,
    dicts: Vec<DictInfo>,
}

const PROFILE_SETTINGS_CACHE_CAPACITY: usize = 8;

/// Keep a bounded cache of session settings and installed Dictionary identities.
struct LookupState {
    profiles: VecDeque<ProfileRequestSettings>,
    upscale: i32,
    dicts: Vec<DictInfo>,
    scan_display: ScanDisplay,
}

impl LookupState {
    fn for_session(&mut self, session: &ProfileSession) -> &ProfileRequestSettings {
        if let Some(index) = self.profiles.iter().position(|profile| profile.session == *session) {
            if index != 0 {
                let cached = self.profiles.remove(index).expect("the profile was found");
                self.profiles.push_front(cached);
            }
        } else {
            let config = session.config();
            let settings = &config.ocr;
            let profile = ProfileRequestSettings {
                session: session.clone(),
                snapshot: SettingsSnapshot {
                    max_passes: settings.max_ocr_passes,
                    upscale: self.upscale,
                    prefer_vertical: settings.prefer_vertical,
                    capture: CaptureSize {
                        w: settings.capture_width,
                        h: settings.capture_height,
                    },
                    scan_alphanumeric: settings.scan_alphanumeric,
                    discard_furigana: settings.discard_furigana,
                },
                language: settings.language.clone(),
                scan_display: ScanDisplay {
                    captures: self.scan_display.captures,
                    highlight: config.popup.highlight_match,
                },
                sentence_mode: config.anki.sentence_mode,
                static_region: config.anki.static_region.map(|[x, y, w, h]| {
                    PhysRect { x, y, w, h }
                }),
                dicts: self.dicts.clone(),
            };
            self.profiles.push_front(profile);
            if self.profiles.len() > PROFILE_SETTINGS_CACHE_CAPACITY {
                self.profiles.pop_back();
            }
        }
        self.profiles.front().expect("profile settings are cached")
    }
}

fn apply_profile_settings(source: &mut TextSource, profile: &ProfileRequestSettings) {
    source.apply_settings(profile.snapshot, &profile.language);
    source.set_profile_scope(&profile.session);
}

fn prepare_session<'a>(
    state: &'a mut LookupState,
    source: &mut TextSource,
    serve: &mut Option<ServeHook>,
    session: &ProfileSession,
) -> &'a ProfileRequestSettings {
    let profile = state.for_session(session);
    apply_profile_settings(source, profile);
    if let Some(hook) = serve {
        hook(source, Some(session));
    }
    profile
}

type ReopenedDict = (Option<Box<dyn Dictionary>>, Vec<DictInfo>);

fn reopen_with_identities(reopen: &ReopenDict) -> Result<ReopenedDict> {
    let fresh = reopen()?;
    let identities = fresh
        .as_ref()
        .map(|d| d.dicts())
        .transpose()
        .context("reading dictionary identities")?
        .unwrap_or_default();
    Ok((fresh, identities))
}

/// Apply one reload to the cache.
/// If a reopen callback exists, use it to inspect the Dictionary file again.
///
/// Without a reopen, `dicts` and the Dictionary handle become stale.
/// A bin that survives its rebuilds therefore supplies a reopen callback.
/// The reopened file supplies the final identities. The bin list contains
/// values from before the rebuild.
fn take_reload(
    s: WorkerSettings,
    reopen: Option<&ReopenDict>,
    dict: &mut Option<Box<dyn Dictionary>>,
    state: &mut LookupState,
) {
    state.profiles.clear();
    state.upscale = s.upscale;
    state.dicts = s.dicts;
    state.scan_display = s.scan_display;
    let Some(reopen) = reopen else { return };
    match reopen_with_identities(reopen) {
        Ok((fresh, identities)) => {
            *dict = fresh;
            state.dicts = identities;
        }
        // Keep the current handle. It still answers. A dropped handle answers nothing.
        Err(e) => eprintln!("chibipop: reopening the dictionary failed: {e:#}"),
    }
}

/// The Worker serves triggers and owns OCR.
fn worker_main(
    settings: WorkerSettings,
    open: impl FnOnce() -> Result<WorkerParts>,
    wake: impl Fn(),
    trigger_rx: mpsc::Receiver<Trigger>,
    result_tx: mpsc::Sender<WorkerResult>,
    startup_tx: mpsc::Sender<Result<Vec<DictInfo>>>,
) {
    let startup_started = Instant::now();
    eprintln!("chibipop: worker startup=start");
    let WorkerParts { capture, ocr, mut dict, reopen_dict, engine, mut serve } = match open() {
        Ok(p) => p,
        Err(e) => {
            let elapsed_ms = startup_started.elapsed().as_secs_f64() * 1000.0;
            eprintln!("chibipop: worker startup=complete outcome=open_failed elapsed_ms={elapsed_ms:.3}");
            let _ = startup_tx.send(Err(e));
            return;
        }
    };

    let dicts: Vec<DictInfo> = match dict.as_ref().map(|d| d.dicts()).transpose().context("reading dictionary identities") {
        Ok(d) => d.unwrap_or_default(),
        Err(e) => {
            let elapsed_ms = startup_started.elapsed().as_secs_f64() * 1000.0;
            eprintln!("chibipop: worker startup=complete outcome=dict_failed elapsed_ms={elapsed_ms:.3}");
            let _ = startup_tx.send(Err(e));
            return;
        }
    };

    let mut source = TextSource::new(capture, ocr, settings.snapshot());
    source.set_show_lookup_log(settings.show_lookup_log);
    let mut state = LookupState {
        profiles: VecDeque::new(),
        upscale: settings.upscale,
        dicts,
        scan_display: settings.scan_display,
    };

    // Clone the list. An Arc adds no needed behavior.
    if startup_tx.send(Ok(state.dicts.clone())).is_err() {
        return; // The main thread no longer waits. Nothing remains to do.
    }
    eprintln!(
        "chibipop: worker startup=complete outcome=ready dicts={} elapsed_ms={:.3}",
        state.dicts.len(),
        elapsed_ms(startup_started),
    );

    // The sender dropped, so stop the Worker.
    loop {
        // Run jobs that the bin queued for the hook before the Worker waits.
        // A nudge that a busy batch consumes cannot leave its job in the queue.
        // An idle Worker with a hook waits. It does not poll
        // (ARCHITECTURE.md#hover-cadence).
        if let Some(hook) = &mut serve {
            hook(&source, None);
        }
        let Ok(first) = trigger_rx.recv() else { break };
        let (lookup, pre) = drain(first, &trigger_rx);
        for change in pre {
            match change {
                Pre::Reload(id, s) => {
                    let started = Instant::now();
                    log_request_start(id, "reload");
                    if let Some(hook) = &mut serve {
                        hook(&source, None);
                    }
                    source.apply_settings(s.snapshot(), &s.language);
                    source.set_show_lookup_log(s.show_lookup_log);
                    take_reload(s, reopen_dict.as_ref(), &mut dict, &mut state);
                    log_state_complete(id, "reload", "applied", started);
                }
                // Take the press-time grab: one full output before any popup exists
                // (ARCHITECTURE.md#hover-cadence). The source stores a failure,
                // so later lookups in the hold report it.
                Pre::Freeze(id, at) => {
                    let started = Instant::now();
                    log_request_start(id, "freeze");
                    let outcome = match source.freeze(at) {
                        Ok(_) => "frozen",
                        Err(e) => {
                            eprintln!("chibipop: the trigger-press grab failed: {e:#}");
                            "failed"
                        }
                    };
                    log_state_complete(id, "freeze", outcome, started);
                }
                Pre::Thaw(id) => {
                    let started = Instant::now();
                    log_request_start(id, "thaw");
                    source.thaw();
                    log_state_complete(id, "thaw", "released", started);
                }
                Pre::CacheBust(id, reply) => {
                    let started = Instant::now();
                    log_request_start(id, "cache_bust");
                    let result = reopen_dict
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("dictionary reopen is unavailable"))
                        .and_then(reopen_with_identities)
                        .map_err(|error| format!("{error:#}"));
                    match result {
                        Ok((fresh, identities)) => {
                            source.clear_lookup_cache();
                            dict = fresh;
                            state.dicts = identities.clone();
                            state.profiles.clear();
                            let _ = reply.send(Ok(identities));
                            log_state_complete(id, "cache_bust", "cleared", started);
                        }
                        Err(error) => {
                            let _ = reply.send(Err(error));
                            log_state_complete(id, "cache_bust", "unchanged", started);
                        }
                    }
                    wake();
                }
                Pre::ReleaseDict(id, reply) => {
                    let started = Instant::now();
                    log_request_start(id, "release_dict");
                    dict = None;
                    state.dicts.clear();
                    state.profiles.clear();
                    source.clear_lookup_cache();
                    let _ = reply.send(());
                    log_state_complete(id, "release_dict", "released", started);
                    wake();
                }
                Pre::Sentence(id, probe) => {
                    let started = Instant::now();
                    log_request_start(id, "sentence");
                    prepare_session(&mut state, &mut source, &mut serve, &probe.session);
                    let outcome = resolve_sentence_safe(&mut source, probe);
                    let elapsed_ms = elapsed_ms(started);
                    eprintln!(
                        "chibipop: worker stage=sentence id={} outcome={} elapsed_ms={elapsed_ms:.3}",
                        id.0,
                        outcome_name(&outcome),
                    );
                    log_request_complete(id, "sentence", &outcome, started);
                    if result_tx.send(WorkerResult { id, outcome }).is_err() {
                        return;
                    }
                    wake();
                }
            }
        }
        let Some((id, lookup)) = lookup else {
            continue;
        };

        // One bad frame does not stop the Worker.
        let kind = lookup.name();
        let started = Instant::now();
        log_request_start(id, kind);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Some(dict) = dict.as_deref() else {
                return LookupOutcome::Hide;
            };
            match lookup {
                Lookup::Hover(h) => {
                    let profile = prepare_session(&mut state, &mut source, &mut serve, &h.session);
                    resolve_trigger(id, &mut source, dict, &engine, profile, *h)
                }
                Lookup::DrillDown { text, session } => {
                    let profile = prepare_session(&mut state, &mut source, &mut serve, &session);
                    resolve_drilldown(
                        id,
                        dict,
                        &engine,
                        &profile.dicts,
                        profile.session.present_config(),
                        &text,
                    )
                }
            }
        }))
        .unwrap_or_else(|_| LookupOutcome::Failed("a hover lookup panicked".to_string()));
        log_request_complete(id, kind, &outcome, started);

        if result_tx.send(WorkerResult { id, outcome }).is_err() {
            break; // The result receiver closed, so stop the Worker.
        }
        wake();
    }
}

/// Resolve one hover from OCR to the presentation.
fn resolve_trigger(
    id: RequestId,
    source: &mut TextSource,
    dict: &dyn Dictionary,
    engine: &LookupEngine,
    state: &ProfileRequestSettings,
    hover: Hover,
) -> LookupOutcome {
    if state.sentence_mode == SentenceMode::Static {
        if let Some(region) = state.static_region {
            return resolve_static(id, source, dict, engine, state, hover, region);
        }
        // No region exists. Continue with line mode.
        eprintln!("chibipop: static mode but no region set; using line mode");
    }
    let started = Instant::now();
    let raw = source.resolve_at_tiled_scanned(hover.at, state.scan_display.captures, hover.mask);
    let (resolved, scan, ocr_lines) = match raw {
        Ok((Some(r), scan, lines)) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "chibipop: worker stage=ocr id={} mode=tiled outcome=resolved lines={} scan_rects={} elapsed_ms={elapsed_ms:.3}",
                id.0,
                lines.len(),
                scan.len(),
            );
            (r, scan, lines)
        }
        Ok((None, scan, lines)) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "chibipop: worker stage=ocr id={} mode=tiled outcome=empty lines={} scan_rects={} elapsed_ms={elapsed_ms:.3}",
                id.0,
                lines.len(),
                scan.len(),
            );
            return LookupOutcome::Hide;
        }
        Err(e) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "chibipop: worker stage=ocr id={} mode=tiled outcome=failed elapsed_ms={elapsed_ms:.3}",
                id.0,
            );
            return LookupOutcome::Failed(format!("{e:#}"));
        }
    };
    let sentence = || match state.sentence_mode {
        SentenceMode::All => crate::text::layout::join_lines(&ocr_lines),
        // `Static` reaches this point only when no region exists.
        // The `Sentence` mode reads the full sentence on add. This line is its fallback.
        SentenceMode::Line | SentenceMode::Static | SentenceMode::Sentence => {
            extract_sentence_line(&resolved.span.text, resolved.span.cursor_byte_offset).to_string()
        }
    };
    // The tiled path is the only path that draws an overlay.
    let outline = state.scan_display.highlight;
    present_lookup(
        dict,
        engine,
        state,
        &resolved,
        sentence,
        scan,
        PresentLog { request_id: Some(id), outline_match: outline },
    )
}

/// Resolve one static region with one capture.
/// [`SentenceMode::Static`] makes the sentence contain all text in the
/// user-drawn box.
fn resolve_static(
    id: RequestId,
    source: &mut TextSource,
    dict: &dyn Dictionary,
    engine: &LookupEngine,
    state: &ProfileRequestSettings,
    hover: Hover,
    region: PhysRect,
) -> LookupOutcome {
    let started = Instant::now();
    let read = match source.resolve_in_region(hover.at, region, hover.mask) {
        Ok(r) => r,
        Err(e) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "chibipop: worker stage=ocr id={} mode=static outcome=failed elapsed_ms={elapsed_ms:.3}",
                id.0,
            );
            return LookupOutcome::Failed(format!("{e:#}"));
        }
    };
    let lines = read.lines;
    let Some(resolved) = read.resolved else {
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "chibipop: worker stage=ocr id={} mode=static outcome=empty lines={} elapsed_ms={elapsed_ms:.3}",
            id.0,
            lines.len(),
        );
        return LookupOutcome::Hide;
    };
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "chibipop: worker stage=ocr id={} mode=static outcome=resolved lines={} elapsed_ms={elapsed_ms:.3}",
        id.0,
        lines.len(),
    );
    // This path draws no capture boxes. It also draws no match outline.
    present_lookup(
        dict,
        engine,
        state,
        &resolved,
        || crate::text::layout::join_lines(&lines),
        Vec::new(),
        PresentLog { request_id: Some(id), outline_match: false },
    )
}

/// Resolve one sentence probe for an Anki add.
///
/// The Controller keeps the hover-time sentence when this read fails or finds no anchor word.
fn resolve_sentence(source: &mut TextSource, probe: SentenceProbe) -> LookupOutcome {
    match source.read_sentence(probe.anchor, probe.orientation, probe.mask) {
        Ok(text) => LookupOutcome::Sentence(text),
        Err(e) => {
            eprintln!("chibipop: sentence probe failed, using the hovered line: {e:#}");
            LookupOutcome::Sentence(None)
        }
    }
}

/// Keep a panic in a platform OCR engine from stopping later Worker requests.
fn resolve_sentence_safe(source: &mut TextSource, probe: SentenceProbe) -> LookupOutcome {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resolve_sentence(source, probe)))
        .unwrap_or_else(|_| {
            eprintln!("chibipop: sentence probe panicked, using the hovered line");
            LookupOutcome::Sentence(None)
        })
}

/// Resolve the text under the cursor, build the presentation, and attach the
/// Anki sentence.
///
/// Add the match outline when the capture path requests it.
/// The sentence is a closure, so a miss does not build it.
/// `scan` contains the rects that the path already collected.
/// When `outline_match` is true, add the match rects last.
/// This order draws the match over the capture boxes.
#[derive(Clone, Copy)]
struct PresentLog {
    request_id: Option<RequestId>,
    outline_match: bool,
}

fn present_lookup(
    dict: &dyn Dictionary,
    engine: &LookupEngine,
    state: &ProfileRequestSettings,
    resolved: &Resolved,
    sentence: impl FnOnce() -> String,
    mut scan: Vec<ScanRect>,
    log: PresentLog,
) -> LookupOutcome {
    let text = &resolved.span.text[resolved.span.cursor_byte_offset..];
    let lookup_started = Instant::now();
    let enabled = EnabledDictionary::new(dict, &state.dicts, state.session.present_config());
    let hits = match engine.run_ocr(&enabled, &resolved.span) {
        Ok(hits) => {
            if let Some(id) = log.request_id {
                let elapsed_ms = lookup_started.elapsed().as_secs_f64() * 1000.0;
                let outcome = if hits.is_empty() { "empty" } else { "complete" };
                eprintln!(
                    "chibipop: worker stage=lookup id={} outcome={outcome} hits={} elapsed_ms={elapsed_ms:.3}",
                    id.0,
                    hits.len(),
                );
            }
            hits
        }
        Err(e) => {
            if let Some(id) = log.request_id {
                let elapsed_ms = lookup_started.elapsed().as_secs_f64() * 1000.0;
                eprintln!(
                    "chibipop: worker stage=lookup id={} outcome=failed elapsed_ms={elapsed_ms:.3}",
                    id.0,
                );
            }
            return LookupOutcome::Failed(format!("{e:#}"));
        }
    };
    if hits.is_empty() {
        return LookupOutcome::Hide;
    }

    let presentation_started = Instant::now();
    let mut presentation = present::build(&hits, &state.dicts, state.session.present_config(), dict);
    presentation.sentence = Some(sentence());
    // `match_len` counts characters of the trimmed input, as `match_highlight` does.
    // Keep the complete trimmed source so a promoted Card can use its own length.
    presentation.surface = presentation
        .top
        .as_ref()
        .and_then(|top| OcrSurface::new(text, top.match_len));
    let matched = present::match_highlight(&resolved.span, presentation.top.as_ref());
    if log.outline_match {
        scan.extend(matched.iter().map(|&rect| ScanRect { rect, kind: ScanKind::Match }));
    }
    if let Some(id) = log.request_id {
        let elapsed_ms = presentation_started.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "chibipop: worker stage=presentation id={} outcome=ready cards={} collapsed={} scan_rects={} elapsed_ms={elapsed_ms:.3}",
            id.0,
            presentation.all_cards.len(),
            presentation.collapsed.len(),
            scan.len(),
        );
    }
    LookupOutcome::Ready {
        presentation: Box::new(presentation),
        anchor: resolved.span.anchor,
        orientation: resolved.orientation,
        matched: matched.first().copied(),
        scan,
    }
}

/// Return the sentence that contains the cursor offset.
///
/// The function takes the OCR line at the cursor, then cuts that line to one
/// sentence with [`sentence::cut_sentence`]. A wide page holds several sentences
/// on one line. A card wants only the sentence of the hovered word.
fn extract_sentence_line(text: &str, cursor_offset: usize) -> &str {
    let mut pos = 0;
    for line in text.split('\n') {
        let end = pos + line.len();
        if cursor_offset >= pos && cursor_offset <= end {
            return sentence::cut_sentence(line, cursor_offset - pos);
        }
        pos = end + 1;
    }
    text
}

/// Run a Dictionary lookup without OCR.
fn resolve_drilldown(
    id: RequestId,
    dict: &dyn Dictionary,
    engine: &LookupEngine,
    dicts: &[DictInfo],
    present_cfg: &PresentConfig,
    text: &str,
) -> LookupOutcome {
    let lookup_started = Instant::now();
    let enabled = EnabledDictionary::new(dict, dicts, present_cfg);
    let hits = match engine.run(&enabled, text) {
        Ok(hits) => {
            let elapsed_ms = lookup_started.elapsed().as_secs_f64() * 1000.0;
            let outcome = if hits.is_empty() { "empty" } else { "complete" };
            eprintln!(
                "chibipop: worker stage=lookup id={} mode=drill_down outcome={outcome} hits={} elapsed_ms={elapsed_ms:.3}",
                id.0,
                hits.len(),
            );
            hits
        }
        Err(e) => {
            let elapsed_ms = lookup_started.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "chibipop: worker stage=lookup id={} mode=drill_down outcome=failed elapsed_ms={elapsed_ms:.3}",
                id.0,
            );
            return LookupOutcome::Failed(format!("{e:#}"));
        }
    };
    if hits.is_empty() {
        return LookupOutcome::Hide;
    }
    let presentation_started = Instant::now();
    let p = present::build(&hits, dicts, present_cfg, dict);
    let elapsed_ms = presentation_started.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "chibipop: worker stage=presentation id={} mode=drill_down outcome=ready cards={} collapsed=0 elapsed_ms={elapsed_ms:.3}",
        id.0,
        p.all_cards.len(),
    );
    LookupOutcome::DrillDown(Box::new(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::layout::{OcrLine, TextGeom};

    #[test]
    fn popup_hover_uses_dictionary_prefixes_without_screen_text() {
        let state = state_with(vec![di(1, "FakeDict")]);
        let outcome = resolve_drilldown(
            RequestId(1),
            &eating_dict(),
            &engine(),
            &state.dicts,
            state.session.present_config(),
            "食べる",
        );
        let LookupOutcome::DrillDown(presentation) = outcome else { panic!("dictionary prefix must resolve") };
        assert_eq!(presentation.top.as_ref().and_then(|card| card.written.as_deref()), Some("食"));
        assert!(presentation.sentence.is_none());
        assert!(presentation.surface.is_none());
    }
    use crate::config::ResolvedConfig;
    use crate::lookup::deconj::Deconjugator;
    use crate::lookup::model::FakeDictionary;
    use crate::text::layout::Orientation;
    
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, LazyLock};
    use std::time::Duration;

    struct ReadLog {
        begins: AtomicUsize,
        ends: AtomicUsize,
        active: AtomicUsize,
        later_begin_saw_closed: AtomicBool,
    }

    impl ReadLog {
        fn new() -> Self {
            Self {
                begins: AtomicUsize::new(0),
                ends: AtomicUsize::new(0),
                active: AtomicUsize::new(0),
                later_begin_saw_closed: AtomicBool::new(false),
            }
        }
    }

    struct SentenceCapture {
        reads: Arc<ReadLog>,
    }

    impl RegionCapture for SentenceCapture {
        fn grab(&mut self, region: PhysRect) -> anyhow::Result<crate::text::Frame> {
            Ok(crate::text::Frame {
                buf: vec![0; (region.w * region.h * 4) as usize],
                w: region.w,
                h: region.h,
                source: "sentence-test",
                fallback: None,
                unchanged: false,
            })
        }

        fn bounds_containing(&self, _p: PhysPoint) -> PhysRect {
            PhysRect { x: 0, y: 0, w: 1000, h: 1000 }
        }

        fn begin_read(&mut self) {
            let begin = self.reads.begins.fetch_add(1, Ordering::SeqCst);
            if begin > 0 && self.reads.active.load(Ordering::SeqCst) == 0 {
                self.reads.later_begin_saw_closed.store(true, Ordering::SeqCst);
            }
            self.reads.active.fetch_add(1, Ordering::SeqCst);
        }

        fn end_read(&mut self) {
            self.reads.ends.fetch_add(1, Ordering::SeqCst);
            self.reads.active.fetch_sub(1, Ordering::SeqCst);
        }
    }

    struct PanickingOcr {
        calls: AtomicUsize,
    }

    impl OcrEngine for PanickingOcr {
        fn recognise(&self, _bgra: &[u8], _w: i32, _h: i32) -> anyhow::Result<Vec<OcrLine>> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("sentence probe OCR panic");
            }
            Ok(Vec::new())
        }

        fn set_language(&mut self, _tag: &str) {}

        fn name(&self) -> &str {
            "panicking-ocr"
        }

        fn provides_geometry(&self) -> bool {
            true
        }
    }

    fn ws(passes: u8) -> WorkerSettings {
        WorkerSettings {
            max_passes: passes,
            upscale: 2,
            prefer_vertical: false,
            capture: CaptureSize::default(),
            scan_alphanumeric: true,
            discard_furigana: true,
            show_lookup_log: false,
            language: "ja".to_string(),
            present_cfg: {
                let mut cfg = ResolvedConfig::default();
                cfg.dictionaries.terms = vec!["FakeDict".to_string()];
                cfg.present_config()
            },
            scan_display: ScanDisplay { captures: false, highlight: false },
            sentence_mode: SentenceMode::Line,
            static_region: None,
            dicts: Vec::new(),
        }
    }

    #[test]
    fn a_panicking_sentence_probe_returns_none_and_closes_live_read_before_later_hover() {
        let settings = ws(1);
        let reads = Arc::new(ReadLog::new());
        let capture_reads = Arc::clone(&reads);
        let (worker, _) = Worker::spawn(
            settings,
            move || -> anyhow::Result<WorkerParts> {
                Ok(WorkerParts {
                    capture: Box::new(SentenceCapture { reads: capture_reads }),
                    ocr: Box::new(PanickingOcr { calls: AtomicUsize::new(0) }),
                    dict: Some(Box::new(eating_dict())),
                    reopen_dict: None,
                    engine: engine(),
                    serve: None,
                })
            },
            || {},
        )
        .expect("the Worker starts before it reads a sentence");

        worker
            .trigger()
            .send(Trigger {
                kind: TriggerKind::Sentence(SentenceProbe {
                    anchor: PhysRect { x: 480, y: 480, w: 40, h: 40 },
                    orientation: Orientation::Horizontal,
                    mask: CaptureMask::NONE,
                    session: test_session(),
                }),
                id: RequestId(1),
            })
            .unwrap();

        let sentence = worker
            .results()
            .recv_timeout(Duration::from_secs(1))
            .expect("a panicking sentence probe must still answer");
        assert_eq!(RequestId(1), sentence.id);
        assert!(matches!(sentence.outcome, LookupOutcome::Sentence(None)));

        worker
            .trigger()
            .send(Trigger {
                kind: TriggerKind::Hover(Hover {
                    at: PhysPoint { x: 480, y: 480 },
                    mask: CaptureMask::NONE,
                    session: test_session(),
                }),
                id: RequestId(2),
            })
            .unwrap();

        let later = worker
            .results()
            .recv_timeout(Duration::from_secs(1))
            .expect("the Worker must handle a later capture request");
        assert_eq!(RequestId(2), later.id);
        assert!(matches!(later.outcome, LookupOutcome::Hide));
        assert!(
            reads.later_begin_saw_closed.load(Ordering::SeqCst),
            "the later capture must begin after the sentence read closes",
        );
        assert_eq!(2, reads.begins.load(Ordering::SeqCst), "sentence and hover each open a read");
        assert_eq!(2, reads.ends.load(Ordering::SeqCst), "every live read must end");
        assert_eq!(0, reads.active.load(Ordering::SeqCst), "no live read may remain open");
    }

    struct ReuseCapture;

    impl RegionCapture for ReuseCapture {
        fn grab(&mut self, region: PhysRect) -> anyhow::Result<crate::text::Frame> {
            Ok(crate::text::Frame {
                buf: vec![0; (region.w * region.h * 4) as usize],
                w: region.w,
                h: region.h,
                source: "cache-test",
                fallback: None,
                unchanged: true,
            })
        }

        fn bounds_containing(&self, _p: PhysPoint) -> PhysRect {
            PhysRect { x: 0, y: 0, w: 1000, h: 1000 }
        }
    }

    struct ReuseOcr {
        calls: Arc<AtomicUsize>,
    }

    impl OcrEngine for ReuseOcr {
        fn recognise(&self, _bgra: &[u8], _w: i32, _h: i32) -> anyhow::Result<Vec<OcrLine>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        }

        fn set_language(&mut self, _tag: &str) {}

        fn name(&self) -> &str {
            "cache-test"
        }

        fn provides_geometry(&self) -> bool {
            true
        }
    }

    fn cache_hover(worker: &Worker, id: u64) -> WorkerResult {
        worker
            .trigger()
            .send(Trigger {
                id: RequestId(id),
                kind: TriggerKind::Hover(Hover {
                    at: PhysPoint { x: 400, y: 400 },
                    mask: CaptureMask::NONE,
                    session: cache_test_session(),
                }),
            })
            .unwrap();
        worker
            .results()
            .recv_timeout(Duration::from_secs(1))
            .expect("the cache test hover must complete")
    }

    #[test]
    fn cache_bust_reopens_dictionary_and_clears_text_source_before_reply() {
        let calls = Arc::new(AtomicUsize::new(0));
        let open_calls = Arc::clone(&calls);
        let settings = ws(1);
        let (worker, _) = Worker::spawn(
            settings,
            move || {
                let calls = Arc::clone(&open_calls);
                Ok(WorkerParts {
                    capture: Box::new(ReuseCapture),
                    ocr: Box::new(ReuseOcr { calls }),
                    dict: Some(one_dict("Before")),
                    reopen_dict: Some(Box::new(|| Ok(Some(one_dict("After"))))),
                    engine: engine(),
                    serve: None,
                })
            },
            || {},
        )
        .expect("the Worker starts");

        assert!(matches!(cache_hover(&worker, 1).outcome, LookupOutcome::Hide));
        assert!(matches!(cache_hover(&worker, 2).outcome, LookupOutcome::Hide));
        assert_eq!(1, calls.load(Ordering::SeqCst));

        let (reply_tx, reply_rx) = mpsc::channel();
        worker
            .trigger()
            .send(Trigger { kind: TriggerKind::CacheBust(reply_tx), id: RequestId(3) })
            .unwrap();
        let identities = reply_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("the cache bust must reply")
            .expect("the fresh dictionary must open");
        assert_eq!(vec![di(7, "After")], identities);

        assert!(matches!(cache_hover(&worker, 4).outcome, LookupOutcome::Hide));
        assert_eq!(2, calls.load(Ordering::SeqCst), "success must require fresh OCR");
    }

    fn di(id: i64, name: &str) -> DictInfo {
        DictInfo { dict_id: id, name: name.to_string() }
    }

    /// Return one Dictionary with the name that the test supplies.
    fn one_dict(name: &str) -> Box<dyn Dictionary> {
        let mut d = crate::lookup::model::FakeDictionary::new();
        d.add_dict(7, name);
        Box::new(d)
    }

    fn profile_session(dicts: &[DictInfo]) -> ProfileSession {
        let mut config = crate::config::Config::default();
        let crate::config::ProfileData::Full { settings } = &mut config.profiles[0].data else {
            panic!("the default fixture profile must be full");
        };
        settings.dictionaries.terms.enabled =
            dicts.iter().map(|dict| dict.name.clone()).collect();
        let catalog = crate::config::ProfileCatalog::new(&config, dicts)
            .expect("the worker test profile must be valid");
        catalog.session(None).expect("the default test profile must resolve")
    }

    fn test_session() -> ProfileSession {
        profile_session(&[di(1, "FakeDict")])
    }
    fn cache_test_session() -> ProfileSession {
        static SESSION: LazyLock<ProfileSession> =
            LazyLock::new(|| profile_session(&[di(7, "Before"), di(8, "After")]));
        SESSION.clone()
    }

    fn lookup_state_with(dicts: Vec<DictInfo>) -> LookupState {
        LookupState {
            profiles: VecDeque::new(),
            upscale: 2,
            dicts,
            scan_display: ScanDisplay { captures: false, highlight: false },
        }
    }

    fn state_with(dicts: Vec<DictInfo>) -> ProfileRequestSettings {
        let session = profile_session(&dicts);
        let mut state = lookup_state_with(dicts);
        state.for_session(&session).clone()
    }

    /// Return a Dictionary with an entry for 食.
    fn eating_dict() -> FakeDictionary {
        let mut d = FakeDictionary::new();
        d.add_dict(1, "FakeDict");
        d.add_term("食", Some("食"), None, "", None, 10, 1);
        d.add_entry(10, 1, r#"["to eat"]"#);
        d
    }

    fn engine() -> LookupEngine {
        LookupEngine::new(Deconjugator::new(Vec::new()))
    }

    /// Dictionary 1 is off with 11 rows. Dictionary 2 is on with 1 row.
    fn off_and_on_dicts() -> (FakeDictionary, Vec<DictInfo>) {
        let mut d = FakeDictionary::new();
        d.add_dict(1, "Off");
        d.add_dict(2, "On");
        for i in 0..11 {
            let written = format!("食{i}");
            d.add_term("食", Some(&written), None, "", None, 100 + i, 1);
            d.add_entry(100 + i, 1, r#"["off"]"#);
        }
        d.add_term("食", Some("食"), None, "", None, 200, 2);
        d.add_entry(200, 2, r#"["on"]"#);
        (d, vec![di(1, "Off"), di(2, "On")])
    }

    fn state_enabling(all: &[DictInfo], enabled: &[DictInfo]) -> ProfileRequestSettings {
        let session = profile_session(enabled);
        lookup_state_with(all.to_vec()).for_session(&session).clone()
    }

    fn hover_resolved() -> Resolved {
        Resolved {
            span: crate::text::TextSpan {
                text: "食".to_string(),
                cursor_byte_offset: 0,
                anchor: PhysRect { x: 0, y: 0, w: 10, h: 10 },
                geom: Vec::new(),
                candidates: Vec::new(),
            },
            orientation: Orientation::Horizontal,
        }
    }

    fn hover_lookup(dict: &FakeDictionary, state: &ProfileRequestSettings) -> LookupOutcome {
        present_lookup(
            dict,
            &engine(),
            state,
            &hover_resolved(),
            String::new,
            Vec::new(),
            PresentLog { request_id: None, outline_match: false },
        )
    }

    #[test]
    fn hover_lookup_ignores_disabled_dictionary_rows() {
        let (dict, all) = off_and_on_dicts();
        let state = state_enabling(&all, &all[1..]);
        let LookupOutcome::Ready { presentation, .. } = hover_lookup(&dict, &state) else {
            panic!("the enabled Dictionary must keep its Card");
        };
        let top = presentation.top.as_ref().expect("the enabled Card must be on top");
        assert_eq!(top.written.as_deref(), Some("食"));
        assert_eq!(presentation.all_cards.len(), 1);

        let none_enabled = state_enabling(&all, &[]);
        assert!(matches!(hover_lookup(&dict, &none_enabled), LookupOutcome::Hide));

        let ocr_resolved = Resolved {
            span: crate::text::TextSpan {
                text: "未".to_string(),
                cursor_byte_offset: 0,
                anchor: PhysRect { x: 0, y: 0, w: 10, h: 10 },
                geom: Vec::new(),
                candidates: vec![crate::text::OcrCandidates {
                    start: 0,
                    char_count: 1,
                    alternatives: vec!["食".to_string()],
                }],
            },
            orientation: Orientation::Horizontal,
        };
        let LookupOutcome::Ready { presentation, .. } = present_lookup(
            &dict,
            &engine(),
            &state,
            &ocr_resolved,
            String::new,
            Vec::new(),
            PresentLog { request_id: None, outline_match: false },
        ) else {
            panic!("OCR candidate recovery must use enabled Dictionary");
        };
        let top = presentation.top.as_ref().expect("recovered Card must be on top");
        assert_eq!(top.written.as_deref(), Some("食"));
        assert_eq!(presentation.all_cards.len(), 1);
        assert!(matches!(
            present_lookup(
                &dict,
                &engine(),
                &none_enabled,
                &ocr_resolved,
                String::new,
                Vec::new(),
                PresentLog { request_id: None, outline_match: false },
            ),
            LookupOutcome::Hide
        ));
    }

    /// The hold uses the box on the hovered line.
    #[test]
    fn a_wrapped_match_gets_one_box_per_line() {
        let mut dict = FakeDictionary::new();
        dict.add_dict(1, "On");
        dict.add_term("勉強", Some("勉強"), None, "", None, 100, 1);
        dict.add_entry(100, 1, r#"["study"]"#);
        let all = vec![di(1, "On")];
        let state = state_enabling(&all, &all);
        let mut resolved = hover_resolved();
        resolved.span.text = "今日勉強中".to_string();
        resolved.span.cursor_byte_offset = "今日".len();
        resolved.span.anchor = PhysRect { x: 140, y: 100, w: 20, h: 20 };
        resolved.span.geom = [(100, 100, 0), (120, 100, 0), (140, 100, 0), (100, 130, 1), (120, 130, 1)]
            .map(|(x, y, line)| TextGeom { char_count: 1, rect: PhysRect { x, y, w: 20, h: 20 }, line })
            .to_vec();

        let LookupOutcome::Ready { matched, scan, .. } = present_lookup(
            &dict,
            &engine(),
            &state,
            &resolved,
            String::new,
            Vec::new(),
            PresentLog { request_id: None, outline_match: true },
        ) else {
            panic!("the wrapped word must match");
        };
        let first = PhysRect { x: 137, y: 97, w: 26, h: 26 };
        let second = PhysRect { x: 97, y: 127, w: 26, h: 26 };
        assert_eq!(Some(first), matched);
        assert_eq!(
            vec![
                ScanRect { rect: first, kind: ScanKind::Match },
                ScanRect { rect: second, kind: ScanKind::Match },
            ],
            scan,
        );
    }

    #[test]
    fn drilldown_ignores_disabled_dictionary_rows() {
        let (dict, all) = off_and_on_dicts();
        let state = state_enabling(&all, &all[1..]);
        let outcome = resolve_drilldown(
            RequestId(1),
            &dict,
            &engine(),
            &state.dicts,
            state.session.present_config(),
            "食",
        );
        let LookupOutcome::DrillDown(presentation) = outcome else {
            panic!("the enabled Dictionary must keep its Card");
        };
        let top = presentation.top.as_ref().expect("the enabled Card must be on top");
        assert_eq!(top.written.as_deref(), Some("食"));
    }

}
