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

/// Emitted when a runtime capability (media adapter or system volume) changes,
/// so the frontend re-reads `get_platform_capabilities`.
pub const CAPABILITIES_CHANGED_EVENT: &str = "platform-capabilities-changed";

// ── Frontend contract (identical to the Windows backend) ───────────

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct SessionInfo {
    pub id: String,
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

/// Whether the system's now-playing source reports playback, for the pet's
/// audio-activity signal. `None` while the adapter is not available, so the
/// caller falls back to its device-level signal.
pub fn now_playing_active() -> Option<bool> {
    (adapter_status() == AdapterStatus::Available)
        .then(|| now_playing().lock().map(|np| np.as_ref().is_some_and(|np| np.playing)).unwrap_or(false))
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
    let payload = value.get("payload")?.as_object()?;
    let title = payload.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
    if title.is_empty() {
        return Some(None);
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
    Some(Some(NowPlaying {
        title: title.to_string(),
        artist: text("artist"),
        app_id,
        playing,
        rate,
        elapsed_us: micros("elapsedTimeMicros"),
        timestamp_us: micros("timestampEpochMicros"),
        duration_us: micros("durationMicros").filter(|d| *d > 0),
    }))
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

fn compose(np: Option<&NowPlaying>, now_us: i64, muted: bool, volume: Option<f32>) -> MediaSnapshot {
    let mut snap = MediaSnapshot { muted, volume: volume.unwrap_or(0.0), ..Default::default() };
    let Some(np) = np else { return snap };
    snap.active = true;
    snap.title = np.title.clone();
    snap.artist = np.artist.clone();
    snap.status = if np.playing { "playing" } else { "paused" }.to_string();
    snap.duration_ms = np.duration_us.map(|d| d / 1000).unwrap_or(0);
    snap.position_ms = position_us(np, now_us) / 1000;
    // MediaRemote has no per-source command availability; offer the controls
    // and surface a rejected command as an error instead.
    snap.can_play = true;
    snap.can_pause = true;
    snap.can_next = true;
    snap.can_prev = true;
    snap.can_seek = snap.duration_ms > 0;
    snap.app_id = np.app_id.clone();
    // MediaRemote exposes only the system's current source, so the switcher
    // shows a single entry (and the UI hides it below two).
    snap.sessions = vec![SessionInfo {
        id: np.app_id.clone(),
        title: np.title.clone(),
        artist: np.artist.clone(),
        playing: np.playing,
    }];
    snap
}

fn now_epoch_us() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0)
}

// ── Shared runtime state ───────────────────────────────────────────

#[derive(Clone, Debug)]
struct Adapter {
    script: PathBuf,
    framework: PathBuf,
}

impl Adapter {
    fn command(&self) -> Command {
        let mut command = Command::new(PERL);
        command.arg(&self.script).arg(&self.framework);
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

fn stream_child() -> &'static Mutex<Option<Child>> {
    static CHILD: Mutex<Option<Child>> = Mutex::new(None);
    &CHILD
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
    let snap = compose(np.as_ref(), now_epoch_us(), muted, volume);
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

/// Candidate (framework, script) pairs: the app bundle first, then — for
/// `tauri dev` / `cargo run`, which run an unbundled binary — the build output.
fn bundled_candidates(app: &AppHandle) -> Vec<(PathBuf, PathBuf)> {
    let mut candidates = Vec::new();
    let resources = app.path().resource_dir().ok();
    if let (Ok(exe), Some(resources)) = (std::env::current_exe(), resources.as_ref()) {
        if let Some(contents) = exe.parent().and_then(Path::parent) {
            candidates.push((
                contents.join("Frameworks").join(FRAMEWORK),
                resources.join("mediaremote").join(SCRIPT),
            ));
        }
    }
    #[cfg(debug_assertions)]
    candidates.push((
        Path::new(env!("MUTSUMI_MEDIAREMOTE_BUILD_DIR")).join(FRAMEWORK),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/mediaremote-adapter/bin").join(SCRIPT),
    ));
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
/// framework binary and script are byte-identical to the bundled ones.
fn stage(app: &AppHandle) -> Result<Adapter, String> {
    let (source_framework, source_script) = bundled_candidates(app)
        .into_iter()
        .find(|(framework, script)| framework_binary(framework).is_file() && script.is_file())
        .ok_or("the bundled MediaRemote adapter was not found")?;

    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("app data directory unavailable: {e}"))?
        .join("mediaremote-adapter");
    let current = root.join("current");
    let staged = Adapter { framework: current.join(FRAMEWORK), script: current.join(SCRIPT) };

    let up_to_date = same_bytes(&framework_binary(&source_framework), &framework_binary(&staged.framework))
        && same_bytes(&source_script, &staged.script);
    if !up_to_date {
        fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
        let scratch = root.join(format!(".staging-{}", std::process::id()));
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch).map_err(|e| format!("create {}: {e}", scratch.display()))?;
        // `ditto` preserves the framework's symlinks; `--noqtn` drops quarantine.
        let copied = Command::new("/usr/bin/ditto")
            .arg("--noqtn")
            .arg(&source_framework)
            .arg(scratch.join(FRAMEWORK))
            .status()
            .map_err(|e| format!("ditto: {e}"))?;
        if !copied.success() {
            let _ = fs::remove_dir_all(&scratch);
            return Err(format!("copying the adapter framework failed ({copied})"));
        }
        fs::copy(&source_script, scratch.join(SCRIPT)).map_err(|e| format!("copy adapter script: {e}"))?;
        let _ = fs::remove_dir_all(&current);
        fs::rename(&scratch, &current).map_err(|e| format!("install adapter copy: {e}"))?;
    }

    strip_quarantine(&current);
    // Never hand perl a file that still carries the flag: Gatekeeper would
    // reject it and may show the user a dialog for every attempt.
    let binary = framework_binary(&staged.framework);
    if xattr::has(&binary, QUARANTINE_XATTR) || xattr::has(&staged.script, QUARANTINE_XATTR) {
        return Err("the adapter copy is still quarantined".into());
    }
    Ok(staged)
}

// ── Stream process ─────────────────────────────────────────────────

fn pid_file(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("mediaremote-adapter").join("stream.pid"))
}

/// A crash or force-quit cannot run the exit hook; reap a stream left over by
/// the previous run, but only if it is still our adapter invocation.
fn reap_orphan(app: &AppHandle, adapter: &Adapter) {
    let Some(pid_file) = pid_file(app) else { return };
    let Some(pid) = fs::read_to_string(&pid_file).ok().and_then(|s| s.trim().parse::<u32>().ok()) else { return };
    let _ = fs::remove_file(&pid_file);
    let Ok(output) = Command::new("/bin/ps").args(["-p", &pid.to_string(), "-o", "command="]).output() else { return };
    let command = String::from_utf8_lossy(&output.stdout);
    if command.contains(&*adapter.script.to_string_lossy()) && command.contains(" stream") {
        let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
    }
}

/// Run one `stream` process to completion, feeding payloads into the shared
/// state. Returns the exit status (`None` if it could not be started).
fn run_stream(app: &AppHandle, adapter: &Adapter) -> Option<std::process::ExitStatus> {
    let mut child = adapter
        .command()
        .args(["stream", "--no-diff", "--micros", "--no-artwork", "--debounce=100"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| log::warn!("media adapter: failed to start stream: {e}"))
        .ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take();
    if let Some(pid_file) = pid_file(app) {
        let _ = fs::write(pid_file, child.id().to_string());
    }
    *stream_child().lock().unwrap() = Some(child);

    // stderr lines are non-fatal diagnostics (e.g. an infinite live duration).
    if let Some(stderr) = stderr {
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                log::debug!("media adapter: {line}");
            }
        });
    }

    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(update) = parse_stream_line(&line) {
            set_status(app, AdapterStatus::Available);
            *now_playing().lock().unwrap() = update;
            publish(app);
        }
    }

    let child = stream_child().lock().unwrap().take();
    if let Some(pid_file) = pid_file(app) {
        let _ = fs::remove_file(pid_file);
    }
    child.and_then(|mut c| c.wait().ok())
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
    reap_orphan(&app, &adapter);
    let _ = self::adapter().set(adapter.clone());

    let mut exits: Vec<Instant> = Vec::new();
    while !stop_flag.load(Ordering::Relaxed) && !SHUTTING_DOWN.load(Ordering::Relaxed) {
        let status = run_stream(&app, &adapter);
        *now_playing().lock().unwrap() = None;
        publish(&app);
        if SHUTTING_DOWN.load(Ordering::Relaxed) {
            return;
        }
        // Upstream contract: a non-zero exit is fatal (the adapter is not
        // entitled / cannot load); re-invoking would only fail again.
        if status.map_or(true, |s| s.code().is_some_and(|code| code != 0)) {
            log::warn!("media adapter stream failed ({status:?}); media controls disabled");
            set_status(&app, AdapterStatus::Unavailable);
            return;
        }
        let now = Instant::now();
        exits.retain(|t| now.duration_since(*t) < RESTART_WINDOW);
        exits.push(now);
        if exits.len() > MAX_RESTARTS {
            log::warn!("media adapter stream keeps exiting; media controls disabled");
            set_status(&app, AdapterStatus::Unavailable);
            return;
        }
        thread::sleep(Duration::from_secs(1 << exits.len().min(4)));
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
        while !stop_flag.load(Ordering::Relaxed) && !SHUTTING_DOWN.load(Ordering::Relaxed) {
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

/// Stop the stream child on app exit (wired to `RunEvent::Exit`).
pub fn shutdown() {
    SHUTTING_DOWN.store(true, Ordering::Relaxed);
    if let Some(child) = stream_child().lock().unwrap().as_mut() {
        let _ = child.kill();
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

fn send(command: u32) -> Result<(), String> {
    run_command(&["send".into(), command.to_string()])
}

/// Seek target in microseconds for an absolute `position_ms`, clamped to the
/// current track; `None` when nothing seekable is playing.
fn seek_target_us(np: Option<&NowPlaying>, position_ms: i64) -> Option<i64> {
    let duration = np?.duration_us?;
    Some((position_ms.max(0) * 1000).min(duration))
}

fn seek_to(position_ms: i64) -> Result<(), String> {
    let np = now_playing().lock().unwrap().clone();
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
    let np = now_playing().lock().unwrap().clone().ok_or("no active media session")?;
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

/// MediaRemote exposes only the system's current source, so there is nothing
/// to pin; accept the call so the shared UI contract stays uniform.
#[tauri::command]
pub fn media_select(_app_id: String) -> Result<(), String> {
    Ok(())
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
        let snap = compose(Some(&np), 0, false, Some(0.5));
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
        let snap = compose(Some(&np), 1_000_000_000, true, Some(0.25));
        assert!(snap.active && snap.can_seek && snap.can_next && snap.can_prev);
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
        let snap = compose(None, 0, false, Some(0.75));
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
        assert!(media_select("anything".into()).is_ok());
    }
}
