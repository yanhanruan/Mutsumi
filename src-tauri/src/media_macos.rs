//! macOS media controller backend — MediaRemote through the bundled adapter.
//!
//! macOS has no public cross-app now-playing API, and since macOS 15.4 the
//! private MediaRemote framework only answers Apple-signed processes. The
//! vendored `mediaremote-adapter` (vendor/mediaremote-adapter, BSD-3) works
//! around that by loading a small framework into the system `/usr/bin/perl`.
//! We run its `stream` command as a long-lived child, mirror the latest
//! now-playing payload into a `MediaSnapshot`, and forward transport controls
//! as one-shot `send` / `seek` invocations. System volume/mute come from public
//! CoreAudio (`system_volume`) and work even when the adapter does not.
//!
//! The adapter only reports the source the system elected as "now playing". A
//! second long-lived child, our own watcher (`src-tauri/macos/media_sources.m`
//! run by `media-sources.pl`, compiled into the same framework), lists every
//! source for the switcher. MediaRemote delivers commands to the elected source
//! whatever player they name, so any other source is shown read-only; if the
//! watcher fails, the switcher falls back to the elected source alone.
//!
//! Downloaded, unsigned builds carry the quarantine flag on every bundled file,
//! and Gatekeeper refuses to let perl load a quarantined framework. Following
//! the maintainer's decision (docs/MACOS-MEDIA-SPIKE.md §7), the adapter is
//! copied out of the app bundle into the app-data directory with the flag
//! removed, and we never attempt to load a copy that still carries it. Any
//! failure degrades `mediaMetadata`/`mediaTransport` to `unavailable`.

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};

use crate::system_volume;

const PERL: &str = "/usr/bin/perl";
const FRAMEWORK: &str = "MediaRemoteAdapter.framework";
const SCRIPT: &str = "mediaremote-adapter.pl";
const SOURCES_SCRIPT: &str = "media-sources.pl";
const QUARANTINE_XATTR: &str = "com.apple.quarantine";
const TICK: Duration = Duration::from_millis(1000);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// Unexpected stream exits tolerated inside `RESTART_WINDOW` before giving up.
const MAX_RESTARTS: usize = 5;
const RESTART_WINDOW: Duration = Duration::from_secs(120);

// MRCommand ids accepted by the adapter's `send` (see src/private/MediaRemote.h).
const CMD_TOGGLE_PLAY_PAUSE: u32 = 2;
const CMD_STOP: u32 = 3;
const CMD_NEXT: u32 = 4;
const CMD_PREVIOUS: u32 = 5;

const READ_ONLY_ERROR: &str = "macOS can only control the system's current now-playing source";

/// Emitted when a runtime capability (media adapter or system volume) changes,
/// so the frontend re-reads `get_platform_capabilities`.
pub const CAPABILITIES_CHANGED_EVENT: &str = "platform-capabilities-changed";

// ── Frontend contract (the Windows backend's, plus two macOS fields) ─

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct SessionInfo {
    pub id: String,
    /// The app's display name (macOS only; without it the UI derives a name
    /// from `id`).
    pub name: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct MediaSnapshot {
    pub active: bool,
    pub title: String,
    pub artist: String,
    pub status: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
    pub muted: bool,
    pub volume: f32,
    pub app_id: String,
    pub sessions: Vec<SessionInfo>,
    /// The shown source can be read but not controlled: it is not the source
    /// the system elected, which is the only one MediaRemote commands reach.
    pub read_only: bool,
}

pub struct MediaState(pub Mutex<MediaSnapshot>);

impl MediaState {
    pub fn new() -> Self {
        Self(Mutex::new(MediaSnapshot::default()))
    }
}

#[tauri::command]
pub fn get_media(state: tauri::State<'_, MediaState>) -> MediaSnapshot {
    state.0.lock().unwrap().clone()
}

// ── Adapter status (feeds platform_capabilities) ───────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterStatus {
    Starting,
    Available,
    Unavailable,
}

static STATUS: AtomicU8 = AtomicU8::new(0);

pub fn adapter_status() -> AdapterStatus {
    match STATUS.load(Ordering::Relaxed) {
        0 => AdapterStatus::Starting,
        1 => AdapterStatus::Available,
        _ => AdapterStatus::Unavailable,
    }
}

/// Whether any now-playing source reports playback, for the pet's
/// audio-activity signal. `None` while the adapter is not available, so the
/// caller falls back to its device-level signal.
pub fn now_playing_active() -> Option<bool> {
    (adapter_status() == AdapterStatus::Available).then(|| {
        let elected = now_playing().lock().map(|np| np.as_ref().is_some_and(|np| np.playing)).unwrap_or(false);
        elected
            || sources()
                .lock()
                .map(|list| list.as_ref().is_some_and(|list| list.iter().any(|s| s.np.playing)))
                .unwrap_or(false)
    })
}

fn set_status(app: &AppHandle, status: AdapterStatus) {
    let value = match status {
        AdapterStatus::Starting => 0,
        AdapterStatus::Available => 1,
        AdapterStatus::Unavailable => 2,
    };
    if STATUS.swap(value, Ordering::Relaxed) != value {
        let _ = app.emit(CAPABILITIES_CHANGED_EVENT, ());
    }
}

// ── Now-playing model ──────────────────────────────────────────────

/// One now-playing payload from the adapter (`--micros --no-artwork`).
#[derive(Clone, Debug, Default, PartialEq)]
struct NowPlaying {
    title: String,
    artist: String,
    /// Owning app: the parent bundle for helper processes (browser renderers).
    app_id: String,
    playing: bool,
    rate: f64,
    elapsed_us: Option<i64>,
    timestamp_us: Option<i64>,
    duration_us: Option<i64>,
}

/// Parse one stdout line of `stream --no-diff`. `Some(None)` is an explicit
/// "nothing is playing" (empty payload); `None` is a line we do not understand.
fn parse_stream_line(line: &str) -> Option<Option<NowPlaying>> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value.get("type")?.as_str()? != "data" {
        return None;
    }
    Some(parse_payload(value.get("payload")?.as_object()?))
}

/// One payload in the adapter's `--micros` keys; `None` without a title.
fn parse_payload(payload: &serde_json::Map<String, serde_json::Value>) -> Option<NowPlaying> {
    let title = payload.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
    if title.is_empty() {
        return None;
    }
    let text = |key: &str| payload.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let micros = |key: &str| payload.get(key).and_then(|v| v.as_f64()).filter(|v| v.is_finite()).map(|v| v as i64);
    let app_id = Some(text("parentApplicationBundleIdentifier"))
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| text("bundleIdentifier"));
    let playing = payload.get("playing").and_then(|v| v.as_bool()).unwrap_or(false);
    let rate = payload
        .get("playbackRate")
        .and_then(|v| v.as_f64())
        .filter(|r| r.is_finite())
        .unwrap_or(if playing { 1.0 } else { 0.0 });
    Some(NowPlaying {
        title: title.to_string(),
        artist: text("artist"),
        app_id,
        playing,
        rate,
        elapsed_us: micros("elapsedTimeMicros"),
        timestamp_us: micros("timestampEpochMicros"),
        duration_us: micros("durationMicros").filter(|d| *d > 0),
    })
}

/// One source from the per-source watcher.
#[derive(Clone, Debug, Default, PartialEq)]
struct Source {
    np: NowPlaying,
    /// The owning app's display name, e.g. "Google Chrome".
    name: String,
}

/// Parse one stdout line of `media-sources.pl`: every titled source, one per
/// app (an app's playing source wins over its paused ones).
fn parse_sources_line(line: &str) -> Option<Vec<Source>> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value.get("type")?.as_str()? != "sources" {
        return None;
    }
    let mut list: Vec<Source> = Vec::new();
    for payload in value.get("sources")?.as_array()?.iter().filter_map(|v| v.as_object()) {
        let Some(np) = parse_payload(payload) else { continue };
        let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let source = Source { np, name };
        match list.iter_mut().find(|s| s.np.app_id == source.np.app_id) {
            Some(kept) if source.np.playing && !kept.np.playing => *kept = source,
            Some(_) => {}
            None => list.push(source),
        }
    }
    Some(list)
}

/// Live position: `elapsed` was sampled at `timestamp`; advance it by the wall
/// clock at the reported playback rate while playing, clamped to the track.
fn position_us(np: &NowPlaying, now_us: i64) -> i64 {
    let mut position = np.elapsed_us.unwrap_or(0);
    if np.playing {
        if let Some(stamp) = np.timestamp_us {
            let since = (now_us - stamp).max(0) as f64;
            position += (since * if np.rate > 0.0 { np.rate } else { 1.0 }) as i64;
        }
    }
    let position = position.max(0);
    match np.duration_us {
        Some(duration) => position.min(duration),
        None => position,
    }
}

/// What the panel shows: the elected source (controllable), another source
/// (read-only), or nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown<'a> {
    Nothing,
    Elected(&'a NowPlaying),
    ReadOnly(&'a NowPlaying),
}

/// Pick the shown source. A pin (an app id, as on Windows) wins while that
/// source exists; otherwise follow the elected source, or — when the elected
/// source has no title (e.g. a DisplayLink placeholder) — another source
/// that is playing.
fn choose<'a>(elected: Option<&'a NowPlaying>, sources: &'a [Source], pin: Option<&str>) -> Shown<'a> {
    if let Some(pin) = pin {
        if let Some(np) = elected.filter(|np| np.app_id == pin) {
            return Shown::Elected(np);
        }
        if let Some(source) = sources.iter().find(|s| s.np.app_id == pin) {
            return Shown::ReadOnly(&source.np);
        }
    }
    match elected {
        Some(np) => Shown::Elected(np),
        None => sources.iter().find(|s| s.np.playing).map_or(Shown::Nothing, |s| Shown::ReadOnly(&s.np)),
    }
}

/// The switcher's entries: every source, with the stream's fresher payload for
/// the elected one (which is listed even if the watcher has not reported it).
fn session_list(elected: Option<&NowPlaying>, sources: &[Source]) -> Vec<SessionInfo> {
    let entry = |np: &NowPlaying, name: &str| SessionInfo {
        id: np.app_id.clone(),
        name: name.to_string(),
        title: np.title.clone(),
        artist: np.artist.clone(),
        playing: np.playing,
    };
    let mut list: Vec<SessionInfo> = sources
        .iter()
        .map(|s| entry(elected.filter(|e| e.app_id == s.np.app_id).unwrap_or(&s.np), &s.name))
        .collect();
    if let Some(np) = elected.filter(|e| !list.iter().any(|s| s.id == e.app_id)) {
        list.insert(0, entry(np, ""));
    }
    list
}

fn compose(
    elected: Option<&NowPlaying>,
    sources: &[Source],
    pin: Option<&str>,
    now_us: i64,
    muted: bool,
    volume: Option<f32>,
) -> MediaSnapshot {
    let mut snap = MediaSnapshot { muted, volume: volume.unwrap_or(0.0), ..Default::default() };
    snap.sessions = session_list(elected, sources);
    let (np, controllable) = match choose(elected, sources, pin) {
        Shown::Nothing => return snap,
        Shown::Elected(np) => (np, true),
        Shown::ReadOnly(np) => (np, false),
    };
    snap.active = true;
    snap.title = np.title.clone();
    snap.artist = np.artist.clone();
    snap.status = if np.playing { "playing" } else { "paused" }.to_string();
    snap.duration_ms = np.duration_us.map(|d| d / 1000).unwrap_or(0);
    snap.position_ms = position_us(np, now_us) / 1000;
    snap.app_id = np.app_id.clone();
    snap.read_only = !controllable;
    // MediaRemote has no per-source command availability; offer the controls
    // for the elected source and surface a rejected command as an error.
    snap.can_play = controllable;
    snap.can_pause = controllable;
    snap.can_next = controllable;
    snap.can_prev = controllable;
    snap.can_seek = controllable && snap.duration_ms > 0;
    snap
}

fn now_epoch_us() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0)
}

// ── Shared runtime state ───────────────────────────────────────────

#[derive(Clone, Debug)]
struct Adapter {
    script: PathBuf,
    sources_script: PathBuf,
    framework: PathBuf,
}

impl Adapter {
    /// The vendored adapter (`stream`, `send`, `seek`, ...).
    fn command(&self) -> Command {
        let mut command = Command::new(PERL);
        command.arg(&self.script).arg(&self.framework);
        command
    }

    /// Our per-source watcher.
    fn sources_command(&self) -> Command {
        let mut command = Command::new(PERL);
        command.arg(&self.sources_script).arg(&self.framework);
        command
    }
}

fn adapter() -> &'static OnceLock<Adapter> {
    static ADAPTER: OnceLock<Adapter> = OnceLock::new();
    &ADAPTER
}

fn now_playing() -> &'static Mutex<Option<NowPlaying>> {
    static NOW_PLAYING: Mutex<Option<NowPlaying>> = Mutex::new(None);
    &NOW_PLAYING
}

/// Every source from the watcher; `None` while it is not reporting.
fn sources() -> &'static Mutex<Option<Vec<Source>>> {
    static SOURCES: Mutex<Option<Vec<Source>>> = Mutex::new(None);
    &SOURCES
}

/// The user-pinned source (app id), or `None` to follow the elected one.
fn pinned() -> &'static Mutex<Option<String>> {
    static PINNED: Mutex<Option<String>> = Mutex::new(None);
    &PINNED
}

fn last_emitted() -> &'static Mutex<Option<MediaSnapshot>> {
    static LAST: Mutex<Option<MediaSnapshot>> = Mutex::new(None);
    &LAST
}

static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// Recompose from the latest payload + live volume, store it, emit on change.
fn publish(app: &AppHandle) {
    let (muted, volume) = system_volume::read();
    let np = now_playing().lock().unwrap().clone();
    let list = sources().lock().unwrap().clone().unwrap_or_default();
    let pin = pinned().lock().unwrap().clone();
    let snap = compose(np.as_ref(), &list, pin.as_deref(), now_epoch_us(), muted, volume);
    if let Some(state) = app.try_state::<MediaState>() {
        *state.0.lock().unwrap() = snap.clone();
    }
    let mut last = last_emitted().lock().unwrap();
    if last.as_ref() != Some(&snap) {
        let _ = app.emit("media-update", &snap);
        *last = Some(snap);
    }
}

// ── Locating and staging the adapter (decision A) ──────────────────

/// Candidate adapter locations: the app bundle first, then — for
/// `tauri dev` / `cargo run`, which run an unbundled binary — the build output.
fn bundled_candidates(app: &AppHandle) -> Vec<Adapter> {
    let mut candidates = Vec::new();
    let resources = app.path().resource_dir().ok();
    if let (Ok(exe), Some(resources)) = (std::env::current_exe(), resources.as_ref()) {
        if let Some(contents) = exe.parent().and_then(Path::parent) {
            candidates.push(Adapter {
                framework: contents.join("Frameworks").join(FRAMEWORK),
                script: resources.join("mediaremote").join(SCRIPT),
                sources_script: resources.join("mediaremote").join(SOURCES_SCRIPT),
            });
        }
    }
    #[cfg(debug_assertions)]
    {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        candidates.push(Adapter {
            framework: Path::new(env!("MUTSUMI_MEDIAREMOTE_BUILD_DIR")).join(FRAMEWORK),
            script: manifest.join("vendor/mediaremote-adapter/bin").join(SCRIPT),
            sources_script: manifest.join("macos").join(SOURCES_SCRIPT),
        });
    }
    candidates
}

fn framework_binary(framework: &Path) -> PathBuf {
    framework.join("Versions/A/MediaRemoteAdapter")
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

mod xattr {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    const XATTR_NOFOLLOW: c_int = 0x0001;

    extern "C" {
        fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize, position: u32, options: c_int) -> isize;
        fn removexattr(path: *const c_char, name: *const c_char, options: c_int) -> c_int;
    }

    fn c_path(path: &Path) -> Option<CString> {
        CString::new(path.as_os_str().as_bytes()).ok()
    }

    pub fn has(path: &Path, name: &str) -> bool {
        let (Some(path), Ok(name)) = (c_path(path), CString::new(name)) else { return true };
        unsafe { getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0, 0, XATTR_NOFOLLOW) >= 0 }
    }

    pub fn remove(path: &Path, name: &str) {
        if let (Some(path), Ok(name)) = (c_path(path), CString::new(name)) {
            unsafe { removexattr(path.as_ptr(), name.as_ptr(), XATTR_NOFOLLOW) };
        }
    }
}

/// Remove the quarantine flag from every entry under `root` (symlinks
/// included, never followed).
fn strip_quarantine(root: &Path) {
    xattr::remove(root, QUARANTINE_XATTR);
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir { strip_quarantine(&path) } else { xattr::remove(&path, QUARANTINE_XATTR) }
        }
    }
}

/// Copy the bundled adapter into `<app data>/mediaremote-adapter/current`,
/// without the quarantine flag. An existing copy is reused only when its
/// framework binary and scripts are byte-identical to the bundled ones.
fn stage(app: &AppHandle) -> Result<Adapter, String> {
    let source = bundled_candidates(app)
        .into_iter()
        .find(|c| framework_binary(&c.framework).is_file() && c.script.is_file() && c.sources_script.is_file())
        .ok_or("the bundled MediaRemote adapter was not found")?;

    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data directory unavailable: {e}"))?
        .join("mediaremote-adapter");
    let current = root.join("current");
    let staged = Adapter {
        framework: current.join(FRAMEWORK),
        script: current.join(SCRIPT),
        sources_script: current.join(SOURCES_SCRIPT),
    };

    let up_to_date = same_bytes(&framework_binary(&source.framework), &framework_binary(&staged.framework))
        && same_bytes(&source.script, &staged.script)
        && same_bytes(&source.sources_script, &staged.sources_script);
    if !up_to_date {
        fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        let scratch = root.join(format!(".staging-{}", std::process::id()));
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch).map_err(|e| format!("create {}: {e}", scratch.display()))?;
        // `ditto` preserves the framework's symlinks; `--noqtn` drops quarantine.
        let copied = Command::new("/usr/bin/ditto")
            .arg("--noqtn")
            .arg(&source.framework)
            .arg(scratch.join(FRAMEWORK))
            .status()
            .map_err(|e| format!("ditto: {e}"))?;
        if !copied.success() {
            let _ = fs::remove_dir_all(&scratch);
            return Err(format!("copying the adapter framework failed ({copied})"));
        }
        fs::copy(&source.script, scratch.join(SCRIPT)).map_err(|e| format!("copy adapter script: {e}"))?;
        fs::copy(&source.sources_script, scratch.join(SOURCES_SCRIPT))
            .map_err(|e| format!("copy sources script: {e}"))?;
        let _ = fs::remove_dir_all(&current);
        fs::rename(&scratch, &current).map_err(|e| format!("install adapter copy: {e}"))?;
    }

    strip_quarantine(&current);
    // Never hand perl a file that still carries the flag: Gatekeeper would
    // reject it and may show the user a dialog for every attempt.
    let binary = framework_binary(&staged.framework);
    if [&binary, &staged.script, &staged.sources_script].iter().any(|path| xattr::has(path, QUARANTINE_XATTR)) {
        return Err("the adapter copy is still quarantined".into());
    }
    Ok(staged)
}

// ── Child processes ────────────────────────────────────────────────

/// A long-lived adapter child: the vendored `stream`, or our sources watcher.
struct Helper {
    label: &'static str,
    pid_file: &'static str,
    child: &'static Mutex<Option<Child>>,
}

static STREAM_CHILD: Mutex<Option<Child>> = Mutex::new(None);
static SOURCES_CHILD: Mutex<Option<Child>> = Mutex::new(None);
static STREAM: Helper = Helper { label: "stream", pid_file: "stream.pid", child: &STREAM_CHILD };
static SOURCES: Helper = Helper { label: "sources watcher", pid_file: "sources.pid", child: &SOURCES_CHILD };

fn pid_file(app: &AppHandle, helper: &Helper) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("mediaremote-adapter").join(helper.pid_file))
}

/// A crash or force-quit cannot run the exit hook; reap a child left over by
/// the previous run, but only if it is still our own invocation (its command
/// line names `script` and contains `marker`).
fn reap_orphan(app: &AppHandle, helper: &Helper, script: &Path, marker: &str) {
    let Some(pid_file) = pid_file(app, helper) else { return };
    let Some(pid) = fs::read_to_string(&pid_file).ok().and_then(|s| s.trim().parse::<u32>().ok()) else { return };
    let _ = fs::remove_file(&pid_file);
    let Ok(output) = Command::new("/bin/ps").args(["-p", &pid.to_string(), "-o", "command="]).output() else { return };
    let command = String::from_utf8_lossy(&output.stdout);
    if command.contains(&*script.to_string_lossy()) && command.contains(marker) {
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
    }
}

/// Run one child to completion, handing each stdout line to `on_line`.
/// Returns the exit status (`None` if it could not be started).
fn run_helper(
    app: &AppHandle,
    helper: &Helper,
    mut command: Command,
    mut on_line: impl FnMut(&str),
) -> Option<std::process::ExitStatus> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| log::warn!("media adapter: failed to start the {}: {e}", helper.label))
        .ok()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let pid_file = pid_file(app, helper);
    if let Some(pid_file) = &pid_file {
        let _ = fs::write(pid_file, child.id().to_string());
    }
    {
        let mut slot = helper.child.lock().unwrap();
        // `shutdown` may have run between the caller's check and the spawn.
        if SHUTTING_DOWN.load(Ordering::Relaxed) {
            let _ = child.kill();
        }
        *slot = Some(child);
    }

    // stderr lines are non-fatal diagnostics (e.g. an infinite live duration).
    if let Some(stderr) = stderr {
        let label = helper.label;
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                log::debug!("media adapter {label}: {line}");
            }
        });
    }

    if let Some(stdout) = stdout {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            on_line(&line);
        }
    }

    let child = helper.child.lock().unwrap().take();
    if let Some(pid_file) = pid_file {
        let _ = fs::remove_file(pid_file);
    }
    child.and_then(|mut c| c.wait().ok())
}

/// Upstream contract, which our watcher follows too: a non-zero exit is fatal
/// (not entitled / cannot load), so re-invoking would only fail again.
fn failed_fatally(status: Option<std::process::ExitStatus>) -> bool {
    status.map_or(true, |s| s.code().is_some_and(|code| code != 0))
}

/// Tolerates `MAX_RESTARTS` unexpected exits inside `RESTART_WINDOW`.
#[derive(Default)]
struct RestartBudget(Vec<Instant>);

impl RestartBudget {
    /// The back-off before the next restart, or `None` once exhausted.
    fn next_delay(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.0.retain(|t| now.duration_since(*t) < RESTART_WINDOW);
        self.0.push(now);
        (self.0.len() <= MAX_RESTARTS).then(|| Duration::from_secs(1 << self.0.len().min(4)))
    }
}

fn running(stop_flag: &AtomicBool) -> bool {
    !stop_flag.load(Ordering::Relaxed) && !SHUTTING_DOWN.load(Ordering::Relaxed)
}

fn supervise(app: AppHandle, stop_flag: Arc<AtomicBool>) {
    let adapter = match stage(&app) {
        Ok(adapter) => adapter,
        Err(e) => {
            log::warn!("media adapter unavailable: {e}");
            set_status(&app, AdapterStatus::Unavailable);
            return;
        }
    };
    reap_orphan(&app, &STREAM, &adapter.script, " stream");
    reap_orphan(&app, &SOURCES, &adapter.sources_script, "");
    let _ = self::adapter().set(adapter.clone());
    {
        let (app, adapter, stop_flag) = (app.clone(), adapter.clone(), stop_flag.clone());
        thread::spawn(move || supervise_sources(app, adapter, stop_flag));
    }

    let mut budget = RestartBudget::default();
    while running(&stop_flag) {
        let mut command = adapter.command();
        command.args(["stream", "--no-diff", "--micros", "--no-artwork", "--debounce=100"]);
        let status = run_helper(&app, &STREAM, command, |line| {
            if let Some(update) = parse_stream_line(line) {
                set_status(&app, AdapterStatus::Available);
                *now_playing().lock().unwrap() = update;
                publish(&app);
            }
        });
        *now_playing().lock().unwrap() = None;
        publish(&app);
        if SHUTTING_DOWN.load(Ordering::Relaxed) {
            return;
        }
        if failed_fatally(status) {
            log::warn!("media adapter stream failed ({status:?}); media controls disabled");
            set_status(&app, AdapterStatus::Unavailable);
            return;
        }
        let Some(delay) = budget.next_delay() else {
            log::warn!("media adapter stream keeps exiting; media controls disabled");
            set_status(&app, AdapterStatus::Unavailable);
            return;
        };
        thread::sleep(delay);
    }
}

/// Keep the per-source watcher running. Losing it only shrinks the switcher
/// back to the elected source; the stream and the controls are unaffected.
fn supervise_sources(app: AppHandle, adapter: Adapter, stop_flag: Arc<AtomicBool>) {
    let mut budget = RestartBudget::default();
    while running(&stop_flag) {
        let status = run_helper(&app, &SOURCES, adapter.sources_command(), |line| {
            if let Some(list) = parse_sources_line(line) {
                *sources().lock().unwrap() = Some(list);
                publish(&app);
            }
        });
        *sources().lock().unwrap() = None;
        publish(&app);
        if SHUTTING_DOWN.load(Ordering::Relaxed) {
            return;
        }
        if failed_fatally(status) {
            log::warn!("media sources watcher failed ({status:?}); showing the current source only");
            return;
        }
        let Some(delay) = budget.next_delay() else {
            log::warn!("media sources watcher keeps exiting; showing the current source only");
            return;
        };
        thread::sleep(delay);
    }
}

/// Start the adapter supervisor and the 1 Hz snapshot ticker (position
/// interpolation + volume), mirroring the Windows poller's cadence.
pub fn spawn(app: AppHandle, stop_flag: Arc<AtomicBool>) {
    {
        let app = app.clone();
        let stop_flag = stop_flag.clone();
        thread::spawn(move || supervise(app, stop_flag));
    }
    thread::spawn(move || {
        let mut volume_was_available = None;
        while running(&stop_flag) {
            let available = system_volume::volume_available();
            if volume_was_available.is_some_and(|was| was != available) {
                let _ = app.emit(CAPABILITIES_CHANGED_EVENT, ());
            }
            volume_was_available = Some(available);
            publish(&app);
            thread::sleep(TICK);
        }
    });
}

/// Stop both children on app exit (wired to `RunEvent::Exit`).
pub fn shutdown() {
    SHUTTING_DOWN.store(true, Ordering::Relaxed);
    for helper in [&STREAM, &SOURCES] {
        if let Some(child) = helper.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }
}

// ── Transport commands ─────────────────────────────────────────────

fn run_command(args: &[String]) -> Result<(), String> {
    let adapter = adapter().get().ok_or("media controls are unavailable")?;
    let mut child = adapter
        .command()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run the media adapter: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => {
                let mut message = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = stderr.read_to_string(&mut message);
                }
                let message = message.trim();
                return Err(if message.is_empty() { format!("media command failed ({status})") } else { message.to_string() });
            }
            None if started.elapsed() > COMMAND_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("media command timed out".into());
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// The elected source, unless the panel is showing a read-only one: commands
/// would reach the elected app instead of the source the user is looking at.
fn command_target() -> Result<Option<NowPlaying>, String> {
    let elected = now_playing().lock().unwrap().clone();
    let list = sources().lock().unwrap().clone().unwrap_or_default();
    let pin = pinned().lock().unwrap().clone();
    target_for(elected, &list, pin.as_deref())
}

fn target_for(elected: Option<NowPlaying>, sources: &[Source], pin: Option<&str>) -> Result<Option<NowPlaying>, String> {
    if matches!(choose(elected.as_ref(), sources, pin), Shown::ReadOnly(_)) {
        return Err(READ_ONLY_ERROR.into());
    }
    Ok(elected)
}

fn send(command: u32) -> Result<(), String> {
    command_target()?;
    run_command(&["send".into(), command.to_string()])
}

/// Seek target in microseconds for an absolute `position_ms`, clamped to the
/// current track; `None` when nothing seekable is playing.
fn seek_target_us(np: Option<&NowPlaying>, position_ms: i64) -> Option<i64> {
    let duration = np?.duration_us?;
    Some((position_ms.max(0) * 1000).min(duration))
}

fn seek_to(position_ms: i64) -> Result<(), String> {
    let np = command_target()?;
    let target = seek_target_us(np.as_ref(), position_ms).ok_or("the current source cannot seek")?;
    run_command(&["seek".into(), target.to_string()])
}

#[tauri::command]
pub fn media_play_pause() -> Result<(), String> {
    send(CMD_TOGGLE_PLAY_PAUSE)
}

#[tauri::command]
pub fn media_next() -> Result<(), String> {
    send(CMD_NEXT)
}

#[tauri::command]
pub fn media_prev() -> Result<(), String> {
    send(CMD_PREVIOUS)
}

#[tauri::command]
pub fn media_stop() -> Result<(), String> {
    send(CMD_STOP)
}

/// Restart the current track (seek to 0).
#[tauri::command]
pub fn media_replay() -> Result<(), String> {
    seek_to(0)
}

/// Seek relative to the live position by `delta_ms` (the ±10 s buttons).
#[tauri::command]
pub fn media_skip(delta_ms: i64) -> Result<(), String> {
    let np = command_target()?.ok_or("no active media session")?;
    let current_ms = position_us(&np, now_epoch_us()) / 1000;
    seek_to(current_ms + delta_ms)
}

/// Seek to an absolute position from the track start (progress bar).
#[tauri::command]
pub fn media_seek(position_ms: i64) -> Result<(), String> {
    seek_to(position_ms)
}

#[tauri::command]
pub fn media_toggle_mute() -> Result<bool, String> {
    system_volume::toggle_mute()
}

fn set_pin(app_id: String) {
    *pinned().lock().unwrap() = Some(app_id).filter(|id| !id.is_empty());
}

/// Pin a source (by app id) for display; an empty string clears the pin and
/// returns to following the elected source. As on Windows, a pin is kept while
/// its source is gone. Only the elected source can be controlled, so a pinned
/// other source is shown read-only.
#[tauri::command]
pub fn media_select(app: AppHandle, app_id: String) {
    set_pin(app_id);
    publish(&app);
}

#[tauri::command]
pub fn media_set_volume(level: f32) -> Result<(), String> {
    system_volume::set_volume(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAYING: &str = r#"{"type":"data","diff":false,"payload":{"title":"Song","artist":"Band","album":"","playing":true,"playbackRate":1,"durationMicros":200000000,"elapsedTimeMicros":10000000,"timestampEpochMicros":1000000000,"bundleIdentifier":"com.apple.WebKit.GPU","parentApplicationBundleIdentifier":"com.apple.Safari","processIdentifier":42}}"#;

    #[test]
    fn parses_a_full_payload_and_prefers_the_parent_app() {
        let np = parse_stream_line(PLAYING).unwrap().unwrap();
        assert_eq!(np.title, "Song");
        assert_eq!(np.artist, "Band");
        assert_eq!(np.app_id, "com.apple.Safari");
        assert!(np.playing);
        assert_eq!(np.duration_us, Some(200_000_000));
    }

    #[test]
    fn empty_payload_means_nothing_is_playing() {
        assert_eq!(parse_stream_line(r#"{"type":"data","diff":false,"payload":{}}"#), Some(None));
        assert_eq!(parse_stream_line(r#"{"type":"data","diff":false,"payload":{"title":"  "}}"#), Some(None));
    }

    #[test]
    fn ignores_lines_it_does_not_understand() {
        assert_eq!(parse_stream_line("Invalid JSON value type in dictionary"), None);
        assert_eq!(parse_stream_line(r#"{"type":"other","payload":{}}"#), None);
    }

    #[test]
    fn missing_duration_is_not_seekable() {
        let line = r#"{"type":"data","diff":false,"payload":{"title":"Live","playing":true,"bundleIdentifier":"com.example"}}"#;
        let np = parse_stream_line(line).unwrap().unwrap();
        assert_eq!(np.duration_us, None);
        assert_eq!(np.app_id, "com.example");
        let snap = compose(Some(&np), &[], None, 0, false, Some(0.5));
        assert!(snap.active);
        assert!(!snap.can_seek);
        assert_eq!(seek_target_us(Some(&np), 5_000), None);
    }

    #[test]
    fn position_advances_while_playing_and_clamps_to_duration() {
        let np = parse_stream_line(PLAYING).unwrap().unwrap();
        // 5 s after the sample: 10 s + 5 s.
        assert_eq!(position_us(&np, 1_005_000_000), 15_000_000);
        // Far past the end clamps to the duration.
        assert_eq!(position_us(&np, 9_000_000_000), 200_000_000);
        let paused = NowPlaying { playing: false, ..np };
        assert_eq!(position_us(&paused, 1_005_000_000), 10_000_000);
    }

    #[test]
    fn composes_the_shared_snapshot_contract() {
        let np = parse_stream_line(PLAYING).unwrap().unwrap();
        let snap = compose(Some(&np), &[], None, 1_000_000_000, true, Some(0.25));
        assert!(snap.active && snap.can_seek && snap.can_next && snap.can_prev);
        assert!(!snap.read_only);
        assert_eq!(snap.status, "playing");
        assert_eq!(snap.position_ms, 10_000);
        assert_eq!(snap.duration_ms, 200_000);
        assert!(snap.muted);
        assert_eq!(snap.volume, 0.25);
        assert_eq!(snap.sessions.len(), 1);
        assert_eq!(snap.sessions[0].id, "com.apple.Safari");
    }

    #[test]
    fn inactive_snapshot_still_carries_volume() {
        let snap = compose(None, &[], None, 0, false, Some(0.75));
        assert!(!snap.active);
        assert!(snap.sessions.is_empty());
        assert!(!snap.can_play);
        assert_eq!(snap.volume, 0.75);
    }

    #[test]
    fn seek_targets_clamp_to_the_track() {
        let np = parse_stream_line(PLAYING).unwrap().unwrap();
        assert_eq!(seek_target_us(Some(&np), -5), Some(0));
        assert_eq!(seek_target_us(Some(&np), 30_000), Some(30_000_000));
        assert_eq!(seek_target_us(Some(&np), 999_000), Some(200_000_000));
        assert_eq!(seek_target_us(None, 1_000), None);
    }

    #[test]
    fn commands_fail_cleanly_before_the_adapter_is_staged() {
        if adapter().get().is_none() {
            assert_eq!(media_play_pause().unwrap_err(), "media controls are unavailable");
        }
    }

    const SOURCES_LINE: &str = r#"{"type":"sources","sources":[
        {"title":"Video","artist":"Channel","bundleIdentifier":"com.google.Chrome","name":"Google Chrome","playing":false,"playbackRate":0,"durationMicros":60000000,"elapsedTimeMicros":20000000,"timestampEpochMicros":1000000000},
        {"bundleIdentifier":"com.apple.Music","name":"Music","playing":false},
        {"title":"Tab A","bundleIdentifier":"com.apple.WebKit.GPU","parentApplicationBundleIdentifier":"com.apple.Safari","name":"Safari","playing":false},
        {"title":"Tab B","bundleIdentifier":"com.apple.WebKit.GPU","parentApplicationBundleIdentifier":"com.apple.Safari","name":"Safari","playing":true,"playbackRate":1}
    ]}"#;

    fn sample_sources() -> Vec<Source> {
        parse_sources_line(&SOURCES_LINE.replace('\n', "")).unwrap()
    }

    fn titled(app_id: &str, title: &str, playing: bool) -> NowPlaying {
        NowPlaying { title: title.into(), app_id: app_id.into(), playing, ..Default::default() }
    }

    #[test]
    fn sources_skip_untitled_entries_and_merge_each_app() {
        let list = sample_sources();
        let ids: Vec<&str> = list.iter().map(|s| s.np.app_id.as_str()).collect();
        assert_eq!(ids, ["com.google.Chrome", "com.apple.Safari"]);
        assert_eq!(list[0].name, "Google Chrome");
        assert_eq!(list[0].np.duration_us, Some(60_000_000));
        // Safari's playing tab wins over its paused one.
        assert_eq!(list[1].np.title, "Tab B");
        assert!(list[1].np.playing);
        assert_eq!(parse_sources_line(PLAYING), None);
        assert_eq!(parse_sources_line("not json"), None);
    }

    #[test]
    fn auto_follows_the_elected_source() {
        let list = sample_sources();
        let elected = titled("com.apple.Music", "Song", false);
        assert_eq!(choose(Some(&elected), &list, None), Shown::Elected(&elected));
    }

    #[test]
    fn untitled_elected_source_falls_back_to_a_playing_one_read_only() {
        let list = sample_sources();
        assert_eq!(choose(None, &list, None), Shown::ReadOnly(&list[1].np));
        let paused: Vec<Source> = list.iter().filter(|s| !s.np.playing).cloned().collect();
        assert_eq!(choose(None, &paused, None), Shown::Nothing);
    }

    #[test]
    fn a_pin_shows_its_source_and_only_the_elected_one_is_controllable() {
        let list = sample_sources();
        let elected = titled("com.google.Chrome", "Video", true);
        assert_eq!(choose(Some(&elected), &list, Some("com.google.Chrome")), Shown::Elected(&elected));
        assert_eq!(choose(Some(&elected), &list, Some("com.apple.Safari")), Shown::ReadOnly(&list[1].np));
        // A pinned source that is gone falls back to the elected one.
        assert_eq!(choose(Some(&elected), &list, Some("com.spotify.client")), Shown::Elected(&elected));
    }

    #[test]
    fn read_only_snapshot_shows_the_track_without_controls() {
        let list = sample_sources();
        let elected = titled("com.apple.Music", "Song", true);
        let snap = compose(Some(&elected), &list, Some("com.google.Chrome"), 2_000_000_000, false, Some(0.5));
        assert!(snap.active && snap.read_only);
        assert_eq!(snap.app_id, "com.google.Chrome");
        assert_eq!(snap.title, "Video");
        assert_eq!(snap.status, "paused");
        assert_eq!(snap.position_ms, 20_000);
        assert_eq!(snap.duration_ms, 60_000);
        assert!(!snap.can_play && !snap.can_pause && !snap.can_next && !snap.can_prev && !snap.can_seek);
    }

    #[test]
    fn the_switcher_lists_every_source_with_the_elected_one_included() {
        let list = sample_sources();
        let elected = titled("com.apple.Music", "Song", true);
        let sessions = compose(Some(&elected), &list, None, 0, false, None).sessions;
        let ids: Vec<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["com.apple.Music", "com.google.Chrome", "com.apple.Safari"]);
        assert_eq!(sessions[0].name, "");
        assert_eq!(sessions[1].name, "Google Chrome");
        // The stream's payload is fresher than the watcher's for the elected app.
        let elected = titled("com.google.Chrome", "Next video", true);
        let sessions = compose(Some(&elected), &list, None, 0, false, None).sessions;
        assert_eq!(sessions.len(), 2);
        assert_eq!((sessions[0].title.as_str(), sessions[0].playing), ("Next video", true));
        assert_eq!(sessions[0].name, "Google Chrome");
    }

    #[test]
    fn commands_are_refused_while_a_read_only_source_is_shown() {
        let list = sample_sources();
        let elected = titled("com.apple.Music", "Song", true);
        assert_eq!(target_for(Some(elected.clone()), &list, Some("com.google.Chrome")), Err(READ_ONLY_ERROR.to_string()));
        assert_eq!(target_for(Some(elected.clone()), &list, None), Ok(Some(elected.clone())));
        assert_eq!(target_for(None, &list, None), Err(READ_ONLY_ERROR.to_string()));
        assert_eq!(target_for(None, &[], None), Ok(None));
    }

    #[test]
    fn restart_budget_backs_off_then_gives_up() {
        let mut budget = RestartBudget::default();
        let delays: Vec<Option<Duration>> = (0..=MAX_RESTARTS).map(|_| budget.next_delay()).collect();
        assert_eq!(delays[0], Some(Duration::from_secs(2)));
        assert_eq!(delays[MAX_RESTARTS - 1], Some(Duration::from_secs(16)));
        assert_eq!(delays[MAX_RESTARTS], None);
    }
}
