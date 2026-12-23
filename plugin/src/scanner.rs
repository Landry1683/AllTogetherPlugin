//! Background plugin scanning controller for the host plugin.
//!
//! The audio thread never touches this module, and the egui editor thread only reads an
//! immutable snapshot and sends commands through a channel. All filesystem work (config/cache
//! JSON), plugin discovery and child-process spawning happen on the dedicated
//! `together-plugin-scanner` thread, one plugin per `together-plugin-scan.exe` process with a
//! timeout. A crashing plugin can only kill its scanner child process and is recorded as failed
//! in the JSON cache; the scan continues.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use host_core::i18n::tr;
use host_core::tr_fmt;
use plugin_scan::{
    CacheEntry, PluginCache, ScanConfig, CACHE_FORMAT_VERSION, DEFAULT_SCAN_TIMEOUT,
    SCANNER_EXE_NAME,
};

/// Configuration for a scan controller (overridable in tests to avoid touching system folders or
/// the user's real cache).
#[derive(Debug, Clone)]
pub struct ScanControllerConfig {
    /// Directory holding `plugin-scan-cache.json` and `plugin-scan-config.json`.
    pub base_dir: PathBuf,
    /// Path to `together-plugin-scan.exe`, if found.
    pub scanner_exe: Option<PathBuf>,
    /// Folders always scanned in addition to the configured user folders.
    pub standard_folders: Vec<PathBuf>,
    /// Maximum time allowed for one plugin in its child process.
    pub timeout: Duration,
}

impl ScanControllerConfig {
    /// Default configuration: `%APPDATA%\AllTogetherPlugin`, standard VST3/CLAP folders and the
    /// scanner binary resolved next to the host plugin module.
    pub fn default_paths() -> Self {
        Self {
            base_dir: plugin_scan::appdata_dir(),
            scanner_exe: resolve_scanner_exe(),
            standard_folders: plugin_scan::standard_plugin_folders(),
            timeout: DEFAULT_SCAN_TIMEOUT,
        }
    }
}

/// Immutable snapshot of the scanner state read by the UI on each frame.
#[derive(Debug, Clone)]
pub struct ScanSnapshot {
    /// Whether the config and cache files have been loaded by the worker thread.
    pub loaded: bool,
    pub config: ScanConfig,
    pub cache: PluginCache,
    pub running: bool,
    /// Number of plugin modules already processed in the current scan.
    pub done: usize,
    /// Total number of plugin modules discovered for the current scan.
    pub total: usize,
    /// Plugin module currently being scanned.
    pub current: Option<String>,
    /// Last status/error message `(text, is_error)`.
    pub message: Option<(String, bool)>,
    /// Resolved scanner binary path (or `None` when missing).
    pub scanner_exe: Option<PathBuf>,
    /// Path of the JSON cache file.
    pub cache_path: PathBuf,
    /// Standard folders displayed as read-only in the UI.
    pub standard_folders: Vec<PathBuf>,
    /// Incremented whenever the cached plugin list changes (lets the browser rebuild its
    /// filtered/grouped model only when needed).
    pub cache_revision: u64,
}

impl Default for ScanSnapshot {
    fn default() -> Self {
        Self {
            loaded: false,
            config: ScanConfig::default(),
            cache: PluginCache::default(),
            running: false,
            done: 0,
            total: 0,
            current: None,
            message: None,
            scanner_exe: None,
            cache_path: PathBuf::new(),
            standard_folders: Vec::new(),
            cache_revision: 0,
        }
    }
}

impl ScanSnapshot {
    /// Copy of the snapshot without the (potentially large) cached plugin list, used to refresh
    /// progress fields during a scan without cloning thousands of cache entries.
    fn meta_only(&self) -> Self {
        Self {
            loaded: self.loaded,
            config: self.config.clone(),
            cache: PluginCache {
                version: self.cache.version,
                scanned_at: self.cache.scanned_at,
                entries: Vec::new(),
            },
            running: self.running,
            done: self.done,
            total: self.total,
            current: self.current.clone(),
            message: self.message.clone(),
            scanner_exe: self.scanner_exe.clone(),
            cache_path: self.cache_path.clone(),
            standard_folders: self.standard_folders.clone(),
            cache_revision: self.cache_revision,
        }
    }

    /// Copies the non-cache fields from `meta` into this snapshot, keeping the cached plugin list.
    fn merge_meta(&mut self, meta: Self) {
        self.loaded = meta.loaded;
        self.config = meta.config;
        self.cache.version = meta.cache.version;
        self.cache.scanned_at = meta.cache.scanned_at;
        self.running = meta.running;
        self.done = meta.done;
        self.total = meta.total;
        self.current = meta.current;
        self.message = meta.message;
        self.scanner_exe = meta.scanner_exe;
        self.cache_path = meta.cache_path;
        self.standard_folders = meta.standard_folders;
        self.cache_revision = meta.cache_revision;
    }
}

enum ScanCommand {
    StartScan,
    AddFolder(PathBuf),
    RemoveFolder(PathBuf),
}

struct Shared {
    snapshot: Mutex<ScanSnapshot>,
    cancel: AtomicBool,
    /// Bumped after every snapshot update so the UI can notice changes without cloning the full
    /// plugin cache on each frame.
    revision: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned mutex only means a panic happened on a non-audio thread; the state is still
    // usable and this code never runs on the audio thread.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn update_snapshot(shared: &Shared, cache_changed: bool, update: impl FnOnce(&mut ScanSnapshot)) {
    let mut snapshot = lock(&shared.snapshot);
    update(&mut snapshot);
    if cache_changed {
        snapshot.cache_revision = snapshot.cache_revision.wrapping_add(1);
    }
    shared.revision.fetch_add(1, Ordering::Release);
}

/// Handle to the background plugin scanner thread.
pub struct ScanController {
    shared: Arc<Shared>,
    sender: Mutex<Option<Sender<ScanCommand>>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl ScanController {
    /// Creates a controller with the default application data directory and standard folders.
    pub fn new() -> Self {
        Self::with_config(ScanControllerConfig::default_paths())
    }

    /// Creates a controller with explicit paths/folders, used by tests.
    pub fn with_config(config: ScanControllerConfig) -> Self {
        let shared = Arc::new(Shared {
            snapshot: Mutex::new(ScanSnapshot {
                loaded: false,
                config: ScanConfig::default(),
                cache: PluginCache::default(),
                running: false,
                done: 0,
                total: 0,
                current: None,
                message: None,
                scanner_exe: config.scanner_exe.clone(),
                cache_path: plugin_scan::cache_path_in(&config.base_dir),
                standard_folders: config.standard_folders.clone(),
                cache_revision: 0,
            }),
            cancel: AtomicBool::new(false),
            revision: AtomicU64::new(0),
        });
        let (sender, receiver) = mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        let spawned = thread::Builder::new()
            .name("together-plugin-scanner".to_string())
            .spawn(move || worker_main(worker_shared, config, receiver));
        match spawned {
            Ok(join) => Self {
                shared,
                sender: Mutex::new(Some(sender)),
                join: Mutex::new(Some(join)),
            },
            Err(error) => {
                update_snapshot(&shared, false, |snapshot| {
                    snapshot.loaded = true;
                    snapshot.message = Some((
                        tr_fmt!("Could not start the scan thread: {error}", "Impossible de démarrer le thread de scan : {error}"),
                        true,
                    ));
                });
                Self {
                    shared,
                    sender: Mutex::new(None),
                    join: Mutex::new(None),
                }
            }
        }
    }

    /// Returns a full snapshot of the current scanner state (used by tests; the UI uses the
    /// incremental [`Self::refresh_snapshot`] instead).
    #[cfg(test)]
    pub fn snapshot(&self) -> ScanSnapshot {
        lock(&self.shared.snapshot).clone()
    }

    /// Updates `snapshot` only when the controller changed since `last_revision`. Progress-only
    /// updates (scan counter/current plugin) refresh metadata without cloning the plugin cache;
    /// the full cache is cloned only when it actually changed.
    pub fn refresh_snapshot(&self, snapshot: &mut ScanSnapshot, last_revision: &mut u64) {
        let (data, revision, full) = {
            let guard = lock(&self.shared.snapshot);
            let revision = self.shared.revision.load(Ordering::Acquire);
            if *last_revision == revision && snapshot.loaded {
                return;
            }
            let needs_cache = !snapshot.loaded || snapshot.cache_revision != guard.cache_revision;
            if needs_cache {
                (guard.clone(), revision, true)
            } else {
                (guard.meta_only(), revision, false)
            }
        };
        if full {
            *snapshot = data;
        } else {
            snapshot.merge_meta(data);
        }
        *last_revision = revision;
    }

    /// Requests a full scan of the standard and configured folders (asynchronous).
    pub fn start_scan(&self) {
        self.send(ScanCommand::StartScan);
    }

    /// Requests the running scan to stop (kills the current scanner child process).
    pub fn cancel_scan(&self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
    }

    /// Adds a user folder to scan and persists the configuration (asynchronous).
    pub fn add_folder(&self, path: PathBuf) {
        self.send(ScanCommand::AddFolder(path));
    }

    /// Removes a user folder from the scan configuration (asynchronous).
    pub fn remove_folder(&self, path: PathBuf) {
        self.send(ScanCommand::RemoveFolder(path));
    }

    fn send(&self, command: ScanCommand) {
        if let Some(sender) = lock(&self.sender).as_ref() {
            let _ = sender.send(command);
        }
    }
}

impl Default for ScanController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ScanController {
    fn drop(&mut self) {
        // Stop any running child scan, close the command channel and wait for the worker thread.
        self.shared.cancel.store(true, Ordering::SeqCst);
        lock(&self.sender).take();
        if let Some(join) = lock(&self.join).take() {
            let _ = join.join();
        }
    }
}

fn set_message(shared: &Shared, text: impl Into<String>, is_error: bool) {
    let text = text.into();
    update_snapshot(shared, false, |snapshot| {
        snapshot.message = Some((text, is_error));
    });
}

fn normalize_folder_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    resolved.to_string_lossy().to_lowercase()
}

fn worker_main(shared: Arc<Shared>, config: ScanControllerConfig, receiver: Receiver<ScanCommand>) {
    let config_path = plugin_scan::config_path_in(&config.base_dir);
    let cache_path = plugin_scan::cache_path_in(&config.base_dir);
    let (loaded_config, config_warning) = plugin_scan::load_config_or_default(&config_path);
    let (loaded_cache, cache_warning) = plugin_scan::load_cache_or_default(&cache_path);
    update_snapshot(&shared, true, |snapshot| {
        snapshot.config = loaded_config;
        snapshot.cache = loaded_cache;
        snapshot.loaded = true;
        snapshot.cache_path = cache_path.clone();
        snapshot.scanner_exe = config.scanner_exe.clone();
        snapshot.standard_folders = config.standard_folders.clone();
        snapshot.message = cache_warning.or(config_warning).map(|warning| (warning, true));
    });

    while let Ok(command) = receiver.recv() {
        match command {
            ScanCommand::AddFolder(path) => {
                let current_config = lock(&shared.snapshot).config.clone();
                let key = normalize_folder_key(&path);
                if current_config
                    .user_folders
                    .iter()
                    .any(|folder| normalize_folder_key(folder) == key)
                {
                    set_message(&shared, tr("This folder is already in the list.", "Ce dossier est déjà dans la liste."), false);
                    continue;
                }
                let mut updated = current_config;
                updated.version = plugin_scan::CONFIG_FORMAT_VERSION;
                updated.user_folders.push(path);
                match plugin_scan::save_config(&config_path, &updated) {
                    Ok(()) => {
                        update_snapshot(&shared, false, |snapshot| {
                            snapshot.config = updated;
                            snapshot.message = Some((
                                tr("Folder added — restart the scan to include it.", "Dossier ajouté — relancez le scan pour l'inclure.").to_string(),
                                false,
                            ));
                        });
                    }
                    Err(error) => set_message(&shared, error, true),
                }
            }
            ScanCommand::RemoveFolder(path) => {
                let current_config = lock(&shared.snapshot).config.clone();
                let key = normalize_folder_key(&path);
                let mut updated = current_config;
                updated
                    .user_folders
                    .retain(|folder| normalize_folder_key(folder) != key);
                match plugin_scan::save_config(&config_path, &updated) {
                    Ok(()) => {
                        update_snapshot(&shared, false, |snapshot| {
                            snapshot.config = updated;
                            snapshot.message = Some((tr("Folder removed.", "Dossier retiré.").to_string(), false));
                        });
                    }
                    Err(error) => set_message(&shared, error, true),
                }
            }
            ScanCommand::StartScan => {
                if lock(&shared.snapshot).running {
                    continue;
                }
                shared.cancel.store(false, Ordering::SeqCst);
                // Mark the scan as running immediately so the UI starts polling/repainting while
                // plugin discovery and the scan itself run on this worker thread.
                update_snapshot(&shared, false, |snapshot| {
                    snapshot.running = true;
                    snapshot.done = 0;
                    snapshot.total = 0;
                    snapshot.current = None;
                    snapshot.message = None;
                });
                run_scan(&shared, &cache_path, &config);
            }
        }
    }
}

fn run_scan(shared: &Arc<Shared>, cache_path: &Path, config: &ScanControllerConfig) {
    let scanner_exe = lock(&shared.snapshot).scanner_exe.clone();
    let Some(scanner_exe) = scanner_exe else {
        update_snapshot(shared, false, |snapshot| {
            snapshot.running = false;
            snapshot.message = Some((
                tr_fmt!(
                    "Scanner binary not found: {SCANNER_EXE_NAME} must be placed next to the plugin (or set via TOGETHER_PLUGIN_SCAN_EXE).", "Binaire de scan introuvable : {SCANNER_EXE_NAME} doit être placé à côté du plugin (ou défini via TOGETHER_PLUGIN_SCAN_EXE)."
                ),
                true,
            ));
        });
        return;
    };
    if !scanner_exe.is_file() {
        update_snapshot(shared, false, |snapshot| {
            snapshot.running = false;
            snapshot.message = Some((
                tr_fmt!("Scanner binary not found: '{}'", "Binaire de scan introuvable : '{}'", scanner_exe.display()),
                true,
            ));
        });
        return;
    }

    let (user_folders, previous_cache) = {
        let snapshot = lock(&shared.snapshot);
        (
            snapshot.config.user_folders.clone(),
            snapshot.cache.clone(),
        )
    };
    let mut folders = config.standard_folders.clone();
    folders.extend(user_folders);
    let discovered = plugin_scan::discover_plugins(&folders);
    update_snapshot(shared, true, |snapshot| {
        snapshot.running = true;
        snapshot.done = 0;
        snapshot.total = discovered.len();
        snapshot.current = None;
        snapshot.message = None;
        snapshot.cache = PluginCache {
            version: CACHE_FORMAT_VERSION,
            scanned_at: None,
            entries: Vec::new(),
        };
    });

    if discovered.is_empty() {
        let cache = PluginCache {
            version: CACHE_FORMAT_VERSION,
            scanned_at: Some(plugin_scan::now_unix_seconds()),
            entries: Vec::new(),
        };
        let save_result = plugin_scan::save_cache(cache_path, &cache);
        update_snapshot(shared, true, |snapshot| {
            snapshot.cache = cache;
            snapshot.running = false;
            snapshot.current = None;
            snapshot.message = Some(match save_result {
                Ok(()) => (
                    tr("No plugins found in the scanned folders.", "Aucun plugin trouvé dans les dossiers analysés.").to_string(),
                    false,
                ),
                Err(error) => (error, true),
            });
        });
        return;
    }

    let cancel = || shared.cancel.load(Ordering::SeqCst);
    let progress_shared = Arc::clone(shared);
    let batch_shared = Arc::clone(shared);
    let entries = plugin_scan::scan_plugins(
        &scanner_exe,
        &discovered,
        config.timeout,
        &cancel,
        &mut |done, total, plugin| {
            update_snapshot(&progress_shared, false, |snapshot| {
                snapshot.done = done;
                snapshot.total = total;
                snapshot.current = Some(plugin.path.display().to_string());
            });
        },
        &mut |batch: &[CacheEntry]| {
            update_snapshot(&batch_shared, true, |snapshot| {
                snapshot.cache.entries.extend(batch.iter().cloned());
            });
        },
    );

    if shared.cancel.load(Ordering::SeqCst) {
        update_snapshot(shared, true, |snapshot| {
            snapshot.cache = previous_cache;
            snapshot.running = false;
            snapshot.current = None;
            snapshot.message = Some((tr("Scan cancelled — cache unchanged.", "Scan annulé — cache inchangé.").to_string(), false));
        });
        return;
    }

    let failed = entries.iter().filter(|entry| entry.is_failed()).count();
    let ok = entries.len() - failed;
    let cache = PluginCache {
        version: CACHE_FORMAT_VERSION,
        scanned_at: Some(plugin_scan::now_unix_seconds()),
        entries,
    };
    let save_result = plugin_scan::save_cache(cache_path, &cache);
    update_snapshot(shared, true, |snapshot| {
        snapshot.cache = cache;
        snapshot.running = false;
        snapshot.current = None;
        snapshot.done = snapshot.total;
        snapshot.message = Some(match save_result {
            Ok(()) => (
                tr_fmt!("Scan complete: {ok} plugin(s) scanned, {failed} failed.", "Scan terminé : {ok} plugin(s) analysé(s), {failed} en échec."),
                failed > 0,
            ),
            Err(error) => (
                tr_fmt!(
                    "Scan complete ({ok} OK, {failed} failed) but could not write the cache: {error}", "Scan terminé ({ok} OK, {failed} en échec) mais écriture du cache impossible : {error}"
                ),
                true,
            ),
        });
    });
}

/// Directory containing the host plugin's own DLL/module.
#[cfg(windows)]
fn current_module_dir() -> Option<PathBuf> {
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };

    fn anchor() {}

    let address = anchor as *const () as *const u16;
    let mut module = HINSTANCE::default();
    // SAFETY: `GetModuleHandleExW` with FROM_ADDRESS resolves the module containing our own
    // function without taking a reference (UNCHANGED_REFCOUNT); `module` is a valid out pointer.
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(address),
            &mut module,
        )
    };
    if !ok.as_bool() {
        return None;
    }
    let mut buffer = vec![0u16; 32768];
    // SAFETY: `buffer` is writable for its length and `module` is a live module handle.
    let len = unsafe { GetModuleFileNameW(module, &mut buffer) } as usize;
    if len == 0 {
        return None;
    }
    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..len.min(buffer.len())]));
    path.parent().map(Path::to_path_buf)
}

#[cfg(unix)]
fn current_module_dir() -> Option<PathBuf> {
    fn anchor() {}

    let address = anchor as *const () as *const std::ffi::c_void;
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a writable `Dl_info`; `dladdr` only fills it and returns 0 when the
    // address does not belong to a loaded shared object.
    if unsafe { libc::dladdr(address, &mut info) } == 0 || info.dli_fname.is_null() {
        return None;
    }
    // SAFETY: `dli_fname` is a NUL-terminated path owned by the dynamic loader.
    let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }
        .to_str()
        .ok()?;
    Path::new(path).parent().map(Path::to_path_buf)
}

#[cfg(not(any(windows, unix)))]
fn current_module_dir() -> Option<PathBuf> {
    None
}

/// Registers the built-in `assets/wavetables` directory shipped next to the plugin bundle so the
/// wavetable generator can always find its bundled presets when opened from a DAW.
pub(crate) fn register_builtin_wavetable_dir() {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(mut dir) = current_module_dir() {
        for _ in 0..5 {
            candidates.push(dir.join("assets").join("wavetables"));
            let Some(parent) = dir.parent().map(Path::to_path_buf) else {
                break;
            };
            dir = parent;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(mut dir) = exe.parent().map(Path::to_path_buf) {
            for _ in 0..5 {
                candidates.push(dir.join("assets").join("wavetables"));
                let Some(parent) = dir.parent().map(Path::to_path_buf) else {
                    break;
                };
                dir = parent;
            }
        }
    }
    if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent) {
        candidates.push(root.join("assets").join("wavetables"));
    }
    if let Some(path) = candidates.into_iter().find(|path| path.is_dir()) {
        host_core::wavetable::set_builtin_wavetable_dir(path);
    }
}

/// Locates `together-plugin-scan.exe`: environment override, then next to the host plugin module
/// (copied there by `cargo xtask bundle`), then next to the current executable, then in
/// `%APPDATA%\AllTogetherPlugin`.
pub fn resolve_scanner_exe() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TOGETHER_PLUGIN_SCAN_EXE").map(PathBuf::from) {
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(dir) = current_module_dir() {
        let candidate = dir.join(SCANNER_EXE_NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            let candidate = dir.join(SCANNER_EXE_NAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let candidate = plugin_scan::appdata_dir().join(SCANNER_EXE_NAME);
    if candidate.is_file() {
        return Some(candidate);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    fn temp_base(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("AllTogetherPluginTests")
            .join(format!(
                "host-scanner-{tag}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_nanos())
                    .unwrap_or(0)
            ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp scanner base");
        dir
    }

    fn target_bundled() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("plugin dir")
            .join("target")
            .join("bundled")
    }

    fn find_scanner_exe() -> PathBuf {
        let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root")
            .to_path_buf();
        let profiles: [&str; 2] = if cfg!(debug_assertions) {
            ["debug", "release"]
        } else {
            ["release", "debug"]
        };
        for profile in profiles {
            let candidate = workspace
                .join("target")
                .join(profile)
                .join(SCANNER_EXE_NAME);
            if candidate.is_file() {
                return candidate;
            }
        }
        panic!(
            "scanner binary {SCANNER_EXE_NAME} not found; run `cargo build --workspace` first"
        );
    }

    fn wait_for(
        controller: &ScanController,
        timeout: Duration,
        mut condition: impl FnMut(&ScanSnapshot) -> bool,
    ) -> ScanSnapshot {
        let start = Instant::now();
        loop {
            let snapshot = controller.snapshot();
            if condition(&snapshot) {
                return snapshot;
            }
            assert!(
                start.elapsed() < timeout,
                "scanner condition not reached in {timeout:?}: {snapshot:?}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn scan_controller_runs_in_background_saves_cache_and_config() {
        let base = temp_base("scan");
        let scanner_exe = find_scanner_exe();
        let controller = ScanController::with_config(ScanControllerConfig {
            base_dir: base.clone(),
            scanner_exe: Some(scanner_exe),
            standard_folders: vec![target_bundled()],
            timeout: Duration::from_secs(20),
        });
        let snapshot = wait_for(&controller, Duration::from_secs(5), |snapshot| {
            snapshot.loaded
        });
        assert!(!snapshot.running);
        assert!(snapshot.cache.entries.is_empty());

        controller.start_scan();
        let snapshot = wait_for(&controller, Duration::from_secs(60), |snapshot| {
            !snapshot.running
                && snapshot
                    .message
                    .as_ref()
                    .is_some_and(|(message, _)| message.starts_with("Scan complete"))
        });
        assert!(snapshot.cache.ok_count() >= 4, "{snapshot:?}");
        assert_eq!(snapshot.cache.failed_count(), 0, "{snapshot:?}");
        assert!(snapshot
            .cache
            .entries
            .iter()
            .any(|entry| entry.path.to_lowercase().ends_with("gain.vst3")
                && entry.name == "Gain"
                && entry.format == "VST3"
                && entry.category == plugin_scan::PluginCategory::Effect));
        assert!(snapshot.cache.entries.iter().any(|entry| {
            entry.path.to_lowercase().ends_with("gain.clap")
                && entry.name == "Gain"
                && entry.format == "CLAP"
        }));
        assert!(snapshot.cache.entries.iter().any(|entry| {
            entry.path.to_lowercase().ends_with("sine.vst3")
                && entry.category == plugin_scan::PluginCategory::Instrument
        }));

        // Cache JSON was written to the configured base directory.
        let cache_path = plugin_scan::cache_path_in(&base);
        let loaded = plugin_scan::load_cache(&cache_path).expect("cache written");
        assert_eq!(loaded.entries.len(), snapshot.cache.entries.len());

        // User folders are persisted in the configuration JSON.
        let user_folder = base.join("mes-plugins");
        std::fs::create_dir_all(&user_folder).unwrap();
        controller.add_folder(user_folder.clone());
        let _ = wait_for(&controller, Duration::from_secs(5), |snapshot| {
            snapshot
                .config
                .user_folders
                .iter()
                .any(|folder| folder == &user_folder)
        });
        let config = plugin_scan::load_config(&plugin_scan::config_path_in(&base))
            .expect("config written");
        assert_eq!(config.user_folders, vec![user_folder.clone()]);

        controller.remove_folder(user_folder);
        let _ = wait_for(&controller, Duration::from_secs(5), |snapshot| {
            snapshot.config.user_folders.is_empty()
        });

        drop(controller);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_controller_handles_missing_scanner_binary_without_blocking() {
        let base = temp_base("missing-exe");
        let controller = ScanController::with_config(ScanControllerConfig {
            base_dir: base.clone(),
            scanner_exe: None,
            standard_folders: vec![target_bundled()],
            timeout: Duration::from_secs(5),
        });
        wait_for(&controller, Duration::from_secs(5), |snapshot| snapshot.loaded);
        controller.start_scan();
        let snapshot = wait_for(&controller, Duration::from_secs(5), |snapshot| {
            snapshot
                .message
                .as_ref()
                .is_some_and(|(message, is_error)| *is_error && message.contains("not found"))
        });
        assert!(!snapshot.running);
        assert!(snapshot.cache.entries.is_empty());
        drop(controller);
        let _ = std::fs::remove_dir_all(&base);
    }
}
