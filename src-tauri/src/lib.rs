use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::Manager;

/// The file each window is showing, by window label (`None` = an untitled document). One
/// process serves every window: a second `md-read file.md` is handed to the running one.
#[derive(Default)]
struct OpenPaths(Mutex<HashMap<String, Option<PathBuf>>>);

/// A command-line path made absolute against the directory the command was run from.
fn absolute(path: &str, cwd: &Path) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// Symlinks and `..` resolved, so the same file reached two ways compares equal.
fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Returns the path this window was opened with (`md-read /path/file.md`), if any.
#[tauri::command]
fn get_argv(window: tauri::Window, paths: tauri::State<OpenPaths>) -> Option<String> {
    let paths = paths.0.lock().unwrap();
    let path = paths.get(window.label())?.as_ref()?;
    Some(path.to_string_lossy().into_owned())
}

/// The page reports the file it now shows (after open, save-as or following a link).
#[tauri::command]
fn set_open_path(window: tauri::Window, paths: tauri::State<OpenPaths>, path: Option<String>) {
    let path = path.map(PathBuf::from);
    paths.0.lock().unwrap().insert(window.label().to_string(), path);
}

/// Handles `md-read [file]` run while the app is already open: raise the window that shows
/// the file, or open a new window for it.
fn open_from_second_launch(app: &tauri::AppHandle, path: Option<PathBuf>) {
    if let Some(path) = &path {
        let wanted = canonical(path);
        let label = {
            let paths = app.state::<OpenPaths>();
            let paths = paths.0.lock().unwrap();
            paths
                .iter()
                .find(|(_, open)| open.as_deref().map(canonical).as_ref() == Some(&wanted))
                .map(|(label, _)| label.clone())
        };
        if let Some(window) = label.and_then(|label| app.get_webview_window(&label)) {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            return;
        }
    }

    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let label = format!("w{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let mut config = app.config().app.windows[0].clone();
    config.label = label.clone();
    // Recorded before the window exists, so its page finds the path as soon as it asks.
    app.state::<OpenPaths>().0.lock().unwrap().insert(label, path);
    match tauri::WebviewWindowBuilder::from_config(app, &config).and_then(|b| b.build()) {
        // GTK may only be touched from the main thread.
        #[cfg(target_os = "linux")]
        Ok(window) => {
            let _ = app.run_on_main_thread(move || sync_header_title(&window));
        }
        #[cfg(not(target_os = "linux"))]
        Ok(_) => {}
        Err(error) => eprintln!("md-read: could not open a window: {error}"),
    }
}

#[tauri::command]
fn read_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

#[tauri::command]
fn write_file(path: String, content: String) -> Result<(), String> {
    std::fs::write(path, content).map_err(|e| e.to_string())
}

/// Finds the Claude Code CLI. Desktop launchers often start apps with a minimal PATH, so the
/// usual install locations are checked too.
fn find_claude() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        for sub in [".local/bin", ".claude/local", ".npm-global/bin", "AppData/Roaming/npm"] {
            dirs.push(home.join(sub));
        }
    }
    dirs.extend(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].map(PathBuf::from));
    dirs.iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

const CLAUDE_TIMEOUT: Duration = Duration::from_secs(240);

/// Runs one headless Claude Code turn with every tool disabled, so Claude can only answer;
/// the app applies any edit itself. Uses the user's own Claude Code login.
fn run_claude(system: &str, prompt: &str) -> Result<String, String> {
    let claude = find_claude()
        .ok_or("Claude Code isn't installed (no `claude` command found).")?;
    let mut child = Command::new(claude)
        .args([
            "-p",
            "--output-format",
            "json",
            "--tools",
            "",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--setting-sources",
            "",
            "--system-prompt",
            system,
        ])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start Claude Code: {e}"))?;

    child
        .stdin
        .take()
        .ok_or("no stdin")?
        .write_all(prompt.as_bytes())
        .map_err(|e| e.to_string())?;

    // Drain both pipes on threads so a full pipe can never stall the child.
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let mut stderr = child.stderr.take().ok_or("no stderr")?;
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > CLAUDE_TIMEOUT {
            let _ = child.kill();
            return Err("Claude took too long to answer.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();

    let json: serde_json::Value = serde_json::from_str(out.trim()).map_err(|_| {
        let detail = if err.trim().is_empty() { out.trim() } else { err.trim() };
        format!("Claude Code failed ({status}): {}", detail.lines().last().unwrap_or(""))
    })?;
    let result = json["result"].as_str().unwrap_or_default().to_string();
    if json["is_error"].as_bool().unwrap_or(false) {
        return Err(format!("Claude Code error: {result}"));
    }
    Ok(result)
}

#[tauri::command]
async fn ask_claude(system: String, prompt: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || run_claude(&system, &prompt))
        .await
        .map_err(|e| e.to_string())?
}

/// Opens a web or mail link in the user's default application.
///
/// On Linux this goes through GTK's launch context instead of the opener plugin. Wayland only
/// lets another window come to the front when the launching app hands over an activation
/// token; without one the browser opens the page behind md-read and nothing seems to happen.
#[tauri::command]
async fn open_external(window: tauri::WebviewWindow, url: String) -> Result<(), String> {
    if !["https://", "http://", "mailto:"].iter().any(|scheme| url.starts_with(scheme)) {
        return Err(format!("refusing to open {url}"));
    }
    #[cfg(target_os = "linux")]
    {
        let (done, result) = std::sync::mpsc::channel();
        let link = url.clone();
        let gtk_side = window.clone();
        window
            .run_on_main_thread(move || {
                let _ = done.send(launch_with_focus(&gtk_side, &link));
            })
            .map_err(|e| e.to_string())?;
        if matches!(result.recv(), Ok(Ok(()))) {
            return Ok(());
        }
        // No handler GTK knows about, or no display: fall back to the plain launcher.
    }
    let _ = &window;
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn launch_with_focus(window: &tauri::WebviewWindow, url: &str) -> Result<(), String> {
    use gtk::prelude::*;
    let gtk_window = window.gtk_window().map_err(|e| e.to_string())?;
    let context = gtk_window.display().app_launch_context();
    gtk::gio::AppInfo::launch_default_for_uri(url, context.as_ref()).map_err(|e| e.to_string())
}

/// On Wayland, tao draws its own GTK header bar and sets its label once at startup, so later
/// title changes reach the compositor but not the visible bar. Keep the bar's label in sync.
#[cfg(target_os = "linux")]
fn sync_header_title(window: &tauri::WebviewWindow) {
    use gtk::prelude::*;
    let Ok(gtk_window) = window.gtk_window() else { return };
    let header = gtk_window
        .titlebar()
        .and_then(|bar| bar.downcast::<gtk::Bin>().ok())
        .and_then(|bin| bin.child())
        .and_then(|child| child.downcast::<gtk::HeaderBar>().ok());
    if let Some(header) = header {
        gtk_window.connect_title_notify(move |w| header.set_title(w.title().as_deref()));
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let cwd = std::env::current_dir().unwrap_or_default();
    let first = std::env::args().nth(1).map(|arg| absolute(&arg, &cwd));
    tauri::Builder::default()
        // Must be the first plugin: a second launch stops here and hands over its arguments.
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let path = argv.get(1).map(|arg| absolute(arg, Path::new(&cwd)));
            let app = app.clone();
            // Off the callback's thread: building a window inside it can deadlock on Windows.
            std::thread::spawn(move || open_from_second_launch(&app, path));
        }))
        .manage(OpenPaths(Mutex::new(HashMap::from([("main".to_string(), first)]))))
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let paths = window.state::<OpenPaths>();
                paths.0.lock().unwrap().remove(window.label());
            }
        })
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        // The window starts hidden and the page shows it once the document is rendered, so the
        // plugin must not show it early (or remember "hidden" from a previous run).
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        & !tauri_plugin_window_state::StateFlags::VISIBLE,
                )
                .build(),
        )
        .setup(|_app| {
            #[cfg(target_os = "linux")]
            if let Some(window) = _app.get_webview_window("main") {
                sync_header_title(&window);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_argv, set_open_path, open_external, read_file, write_file, ask_claude])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
