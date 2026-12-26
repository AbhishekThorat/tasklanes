//! Tasklanes desktop app. Every command is a thin wrapper over `tl_core::service::Service`,
//! which the core tests drive directly. No server, no ports: the page talks to Rust over Tauri's
//! IPC, and terminal output streams over a channel per view.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tl_core::engine::{
    CancelResult, DirtyClone, DoneCheck, DoneOpts, DoneResult, Engine, HistoryEntry, InitOpts,
    Leftovers, NewTask, RepoPatch,
};
use tl_core::error::{err, TsError};
use tl_core::service::{bin_dir_with_ts, Created, RepoView, Service, State as AppState};
use tl_core::skills::Skill;
use tl_core::term::{TermInfo, TermOpts};

type Svc = Arc<Service>;
type R<T> = Result<T, TsError>;

/// Git and file work runs off the UI thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| err("PANIC", e.to_string()))?
}

#[tauri::command]
async fn state(s: State<'_, Svc>) -> R<AppState> {
    let s = s.inner().clone();
    blocking(move || s.state()).await
}

#[tauri::command]
async fn create_task(
    s: State<'_, Svc>,
    title: String,
    description: Option<String>,
    repos: Option<Vec<String>>,
    folder: Option<String>,
) -> R<Created> {
    let s = s.inner().clone();
    let opts = NewTask {
        title,
        description,
        repos: repos.unwrap_or_default(),
        branch: None,
        folder: folder.filter(|f| !f.is_empty()).map(PathBuf::from),
    };
    blocking(move || s.create_task(&opts, true)).await
}

#[tauri::command]
async fn open_term(s: State<'_, Svc>, task_id: String, repo: Option<String>) -> R<TermInfo> {
    let s = s.inner().clone();
    blocking(move || match repo {
        Some(r) => s.open_term_in(&task_id, &r),
        None => s.open_term(&task_id),
    })
    .await
}

/// Park: closes the task's terminals and sets it aside; resume opens a fresh terminal.
#[tauri::command]
async fn park(s: State<'_, Svc>, task_id: String) -> R<()> {
    let s = s.inner().clone();
    blocking(move || s.park(&task_id)).await
}

/// Drag to reorder: the task goes just before `anchor_id` in the list, or just after it.
#[tauri::command]
async fn move_task(s: State<'_, Svc>, task_id: String, anchor_id: String, after: bool) -> R<()> {
    let s = s.inner().clone();
    blocking(move || s.move_task(&task_id, &anchor_id, after)).await
}

#[tauri::command]
async fn resume(s: State<'_, Svc>, task_id: String) -> R<TermInfo> {
    let s = s.inner().clone();
    blocking(move || s.resume(&task_id)).await
}

/// Worktrees an agent made itself on a task's branch join that task (polled by the page).
#[tauri::command]
async fn adopt_worktrees(s: State<'_, Svc>) -> R<usize> {
    let s = s.inner().clone();
    blocking(move || s.adopt_worktrees().map(|v| v.len())).await
}

#[tauri::command]
fn close_term(s: State<'_, Svc>, term_id: String) {
    s.terms.close(&term_id);
}

/// Output waiting to go to one view. The pty reader appends; a sender thread flushes.
struct Batch {
    buf: Mutex<String>,
    cv: Condvar,
}

/// How long the sender waits after the first byte, so a burst leaves as one message. Every
/// channel message costs a trip through the webview's main thread; TUIs like Claude Code redraw
/// in hundreds of small writes a second, which as separate messages made the terminal lag.
const BATCH_WINDOW: Duration = Duration::from_millis(4);
/// A flush never waits past this size, so a huge burst still streams.
const BATCH_MAX: usize = 256 * 1024;
/// Output after this long without any is sent at once (typing stays instant).
const BATCH_QUIET: Duration = Duration::from_millis(30);

/// Streams the terminal's scrollback, then its live output, to `on_data`, in order, batched.
#[tauri::command]
fn term_attach(s: State<'_, Svc>, term_id: String, on_data: Channel<String>) -> R<u64> {
    let batch = Arc::new(Batch {
        buf: Mutex::new(String::new()),
        cv: Condvar::new(),
    });
    let sender = batch.clone();
    std::thread::spawn(move || {
        let mut last = Instant::now() - BATCH_QUIET;
        loop {
            let mut g = sender.buf.lock().unwrap();
            while g.is_empty() {
                // The sink (held by the terminal) is the only other owner: once it's dropped by
                // detach or close, nothing more can arrive.
                if Arc::strong_count(&sender) == 1 {
                    return;
                }
                g = sender
                    .cv
                    .wait_timeout(g, Duration::from_millis(250))
                    .unwrap()
                    .0;
            }
            // After a quiet spell (a keystroke's echo) send at once; while output keeps coming, batch.
            if last.elapsed() < BATCH_QUIET && g.len() < BATCH_MAX {
                drop(g);
                std::thread::sleep(BATCH_WINDOW);
                g = sender.buf.lock().unwrap();
            }
            let out = std::mem::take(&mut *g);
            drop(g);
            last = Instant::now();
            if on_data.send(out).is_err() {
                return; // the view is gone
            }
        }
    });
    s.attach(
        &term_id,
        Box::new(move |d| {
            batch.buf.lock().unwrap().push_str(d);
            batch.cv.notify_one();
        }),
    )
}

#[tauri::command]
fn term_detach(s: State<'_, Svc>, term_id: String, sub: u64) {
    s.terms.detach(&term_id, sub);
}

// Keystrokes stay synchronous (main thread, in order): spawning them would reorder typing.
#[tauri::command]
fn term_input(s: State<'_, Svc>, term_id: String, data: String) -> R<()> {
    s.terms.input(&term_id, &data)
}

#[tauri::command]
fn term_resize(s: State<'_, Svc>, term_id: String, cols: u16, rows: u16) -> R<()> {
    s.terms.resize(&term_id, cols, rows)
}

#[tauri::command]
async fn repos(s: State<'_, Svc>, task_id: String) -> R<Vec<RepoView>> {
    let s = s.inner().clone();
    blocking(move || s.repos(&task_id)).await
}

#[tauri::command]
async fn remove_repo(s: State<'_, Svc>, task_id: String, repo: String) -> R<()> {
    let s = s.inner().clone();
    blocking(move || s.remove_repo(&task_id, &repo)).await
}

#[tauri::command]
async fn diff(
    s: State<'_, Svc>,
    task_id: String,
    mode: String,
    repo: Option<String>,
) -> R<Vec<RepoPatch>> {
    let s = s.inner().clone();
    blocking(move || s.diff(&task_id, &mode, repo.as_deref().filter(|r| !r.is_empty()))).await
}

#[tauri::command]
async fn done_check(s: State<'_, Svc>, task_id: String) -> R<DoneCheck> {
    let s = s.inner().clone();
    blocking(move || s.done_check(&task_id)).await
}

#[tauri::command]
async fn done(
    app: tauri::AppHandle,
    s: State<'_, Svc>,
    task_id: String,
    force: bool,
    leftovers: Option<Leftovers>,
) -> R<DoneResult> {
    let s = s.inner().clone();
    // The page shows these as the steps of its "Finishing…" dialog.
    blocking(move || {
        let tid = task_id.clone();
        s.done_with(&task_id, DoneOpts { force, leftovers }, &move |step| {
            let _ = app.emit("done-progress", (&tid, step));
        })
    })
    .await
}

#[tauri::command]
async fn sync_base(s: State<'_, Svc>, task_id: String, force: bool) -> R<bool> {
    let s = s.inner().clone();
    blocking(move || s.sync(&task_id, force)).await
}

#[tauri::command]
async fn init_workspace(s: State<'_, Svc>, path: String) -> R<()> {
    let s = s.inner().clone();
    blocking(move || {
        s.engine
            .init(&PathBuf::from(path), &InitOpts::default())
            .map(|_| ())
    })
    .await
}

/// A native folder picker. Returns None if cancelled.
#[tauri::command]
async fn pick_folder(app: tauri::AppHandle) -> R<Option<String>> {
    blocking(move || {
        Ok(app
            .dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.display().to_string()))
    })
    .await
}

/// Opens a task's folder in Finder. Only task folders: the page can't name an arbitrary path.
#[tauri::command]
async fn reveal(s: State<'_, Svc>, task_id: String) -> R<()> {
    let s = s.inner().clone();
    blocking(move || {
        // The folder the user picked, else the task folder if it holds worktrees, else where
        // its terminals start.
        let reg = s.engine.load()?;
        let t = s.engine.get_task(&task_id)?;
        let dir = match &t.cwd {
            Some(c) => c.clone(),
            None if !t.repos.is_empty() || !t.owned => t.folder.clone(),
            None => Engine::start_dir(&reg, &t),
        };
        // A folder with an extension may be a bundle (`X.app`), which `open` would launch:
        // reveal those in Finder instead of opening them.
        let mut open = std::process::Command::new("open");
        if dir.extension().is_some() {
            open.arg("-R");
        }
        open.arg(&dir)
            .status()
            .map_err(|e| err("IO", e.to_string()))?;
        Ok(())
    })
    .await
}

/// Cancel: hangs up the task's terminals and removes everything it made (the page confirms
/// first, showing done_check).
#[tauri::command]
async fn cancel(s: State<'_, Svc>, task_id: String) -> R<CancelResult> {
    let s = s.inner().clone();
    blocking(move || s.cancel(&task_id)).await
}

/// Finished tasks, newest first (kept in the home, on this Mac only).
#[tauri::command]
async fn history(s: State<'_, Svc>) -> R<Vec<HistoryEntry>> {
    let s = s.inner().clone();
    blocking(move || s.history()).await
}

#[tauri::command]
async fn clear_history(s: State<'_, Svc>) -> R<()> {
    let s = s.inner().clone();
    blocking(move || s.clear_history()).await
}

/// "Work in a folder": None resets to the default start folder.
#[tauri::command]
async fn set_task_cwd(s: State<'_, Svc>, task_id: String, path: Option<String>) -> R<()> {
    let s = s.inner().clone();
    blocking(move || {
        s.set_task_cwd(
            &task_id,
            path.filter(|p| !p.is_empty())
                .as_deref()
                .map(std::path::Path::new),
        )
        .map(|_| ())
    })
    .await
}

#[tauri::command]
async fn skills(s: State<'_, Svc>) -> R<Vec<Skill>> {
    let s = s.inner().clone();
    blocking(move || Ok(s.skills())).await
}

/// Opens the skills folder in Finder, to add or edit skills.
#[tauri::command]
async fn reveal_skills(s: State<'_, Svc>) -> R<()> {
    let s = s.inner().clone();
    blocking(move || {
        let _ = tl_core::skills::ensure_builtin(&s.engine.home);
        std::process::Command::new("open")
            .arg(tl_core::skills::skills_dir(&s.engine.home))
            .status()
            .map_err(|e| err("IO", e.to_string()))?;
        Ok(())
    })
    .await
}

#[tauri::command]
async fn dirty_clones(s: State<'_, Svc>) -> R<Vec<DirtyClone>> {
    let s = s.inner().clone();
    blocking(move || s.dirty_clones()).await
}

/// Page errors and smoke-test steps land on stderr, so a failing page is visible in logs.
#[tauri::command]
fn debug_log(msg: String) {
    eprintln!("[page] {msg}");
}

/// Debug builds only: TL_SMOKE=1 makes the page drive itself through every flow (see ui/smoke.js).
/// TL_SMOKE=demo plays the recorded demo instead (ui/demo.js); a release build with the `demo`
/// feature allows that too, so the recording shows the real, optimized app.
#[tauri::command]
fn smoke_mode() -> Option<String> {
    if cfg!(debug_assertions) || cfg!(feature = "demo") {
        std::env::var("TL_SMOKE").ok().filter(|s| !s.is_empty())
    } else {
        None
    }
}

/// Quitting hangs up every terminal, so the page asks first (it knows what is running). Until the
/// page says it is listening, nothing is guarded: a page that failed to load must not trap the app.
#[derive(Default)]
struct QuitGate {
    page_ready: AtomicBool,
    allowed: AtomicBool,
}

/// The page calls this once its quit dialog is wired up.
#[tauri::command]
fn quit_guard_ready(g: State<'_, Arc<QuitGate>>) {
    g.page_ready.store(true, Ordering::SeqCst);
}

/// The page confirmed (or had nothing to lose): really quit.
#[tauri::command]
fn quit_app(app: AppHandle, g: State<'_, Arc<QuitGate>>) {
    g.allowed.store(true, Ordering::SeqCst);
    app.exit(0);
}

/// Quit from the Dock's menu, logout or `osascript 'quit app'`: macOS asks the app delegate
/// `applicationShouldTerminate:`. tao's delegate doesn't answer it, so macOS terminates at once,
/// past the page's quit dialog. This adds the method to tao's delegate class: cancel, and let the
/// page ask (it quits through `quit_app`, which then answers "terminate now").
#[cfg(target_os = "macos")]
mod dock_quit {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use std::sync::OnceLock;
    use tauri::AppHandle;

    static APP: OnceLock<AppHandle> = OnceLock::new();
    const CANCEL: usize = 0; // NSTerminateCancel
    const NOW: usize = 1; // NSTerminateNow

    extern "C-unwind" fn should_terminate(
        _this: &AnyObject,
        _cmd: Sel,
        _sender: *mut AnyObject,
    ) -> usize {
        match APP.get() {
            Some(app) if super::request_quit(app) => CANCEL,
            _ => NOW,
        }
    }

    /// Call once, on the main thread, after the event loop (and so tao's delegate) exists.
    pub fn install(app: &AppHandle) {
        if APP.set(app.clone()).is_err() {
            return;
        }
        // SAFETY: main thread; the delegate is tao's live object; the function matches the
        // selector's signature (`- (NSApplicationTerminateReply)applicationShouldTerminate:(id)`,
        // type encoding "Q@:@"), and class_addMethod leaves an existing method alone.
        unsafe {
            let nsapp: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if nsapp.is_null() {
                return;
            }
            let delegate: *mut AnyObject = msg_send![nsapp, delegate];
            if delegate.is_null() {
                return;
            }
            let cls = objc2::ffi::object_getClass(delegate) as *mut AnyClass;
            let imp: Imp = std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
                Imp,
            >(should_terminate);
            objc2::ffi::class_addMethod(
                cls,
                sel!(applicationShouldTerminate:),
                imp,
                c"Q@:@".as_ptr(),
            );
        }
    }
}

/// ⌘Q, the window's close button, ⌘⇧W: let the page show what would be lost, or quit if it can't.
/// Returns true when the quit was held back for the page to decide.
fn request_quit(app: &AppHandle) -> bool {
    let g = app.state::<Arc<QuitGate>>();
    if g.allowed.load(Ordering::SeqCst) {
        return false;
    }
    if !g.page_ready.load(Ordering::SeqCst) || app.emit("quit-requested", ()).is_err() {
        g.allowed.store(true, Ordering::SeqCst);
        return false;
    }
    true
}

/// The menu bar. Its accelerators are native, so they work while a terminal has focus (xterm
/// never sees them); each `ui:` item is forwarded to the page as a `menu` event.
fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, text: &str, accel: Option<&str>| {
        MenuItem::with_id(app, format!("ui:{id}"), text, true, accel)
    };
    let sep = || PredefinedMenuItem::separator(app);
    let quit = MenuItem::with_id(app, "quit", "Quit Tasklanes", true, Some("CmdOrCtrl+Q"))?;
    #[cfg(target_os = "macos")]
    let app_menu = Submenu::with_items(
        app,
        "Tasklanes",
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &sep()?,
            &PredefinedMenuItem::services(app, None)?,
            &sep()?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &sep()?,
            &quit,
        ],
    )?;
    let file = Submenu::with_items(
        app,
        "File",
        true,
        &[
            &item("new-task", "New Task…", Some("CmdOrCtrl+N"))?,
            &item("new-term", "New Terminal", Some("CmdOrCtrl+T"))?,
            &sep()?,
            &item("close-term", "Close Terminal", Some("CmdOrCtrl+W"))?,
            &MenuItem::with_id(
                app,
                "close-window",
                "Close Window",
                true,
                Some("CmdOrCtrl+Shift+W"),
            )?,
            #[cfg(not(target_os = "macos"))]
            &quit,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &sep()?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let view = Submenu::with_items(
        app,
        "View",
        true,
        &[
            &item("focus", "Toggle Side Panels", Some("CmdOrCtrl+Shift+F"))?,
            &item("changes", "Show Changes", Some("CmdOrCtrl+Shift+D"))?,
            &sep()?,
            &PredefinedMenuItem::fullscreen(app, None)?,
        ],
    )?;
    let go = Submenu::with_items(
        app,
        "Go",
        true,
        &[
            &item("next-term", "Next Terminal", Some("CmdOrCtrl+Alt+Right"))?,
            &item("prev-term", "Previous Terminal", Some("CmdOrCtrl+Alt+Left"))?,
            &sep()?,
            &item("next-task", "Next Task", Some("CmdOrCtrl+Alt+Down"))?,
            &item("prev-task", "Previous Task", Some("CmdOrCtrl+Alt+Up"))?,
        ],
    )?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
        ],
    )?;
    Menu::with_items(
        app,
        &[
            #[cfg(target_os = "macos")]
            &app_menu,
            &file,
            &edit,
            &view,
            &go,
            &window,
        ],
    )
}

fn main() {
    let engine = Engine::from_env();
    let bin = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(bin_dir_with_ts);
    let opts = TermOpts::from_env(engine.home.clone(), bin);
    let svc: Svc = Arc::new(Service::new(engine, opts));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(svc.clone())
        .manage(Arc::new(QuitGate::default()))
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "quit" | "close-window" => {
                if !request_quit(app) {
                    app.exit(0);
                }
            }
            id => {
                if let Some(act) = id.strip_prefix("ui:") {
                    let _ = app.emit("menu", act);
                }
            }
        })
        .on_window_event(|w, ev| {
            if let WindowEvent::CloseRequested { api, .. } = ev {
                if request_quit(w.app_handle()) {
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            state,
            create_task,
            open_term,
            close_term,
            park,
            resume,
            move_task,
            adopt_worktrees,
            term_attach,
            term_detach,
            term_input,
            term_resize,
            repos,
            remove_repo,
            diff,
            sync_base,
            done_check,
            done,
            init_workspace,
            pick_folder,
            reveal,
            cancel,
            history,
            clear_history,
            set_task_cwd,
            skills,
            reveal_skills,
            dirty_clones,
            debug_log,
            smoke_mode,
            quit_guard_ready,
            quit_app
        ])
        .setup(|app| {
            let menu = build_menu(app.handle())?;
            app.set_menu(menu)?;
            #[cfg(target_os = "macos")]
            dock_quit::install(app.handle());
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("Tasklanes");
                // The demo is recorded at a fixed size, so every take frames the same.
                if smoke_mode().as_deref() == Some("demo") {
                    let _ = w.set_size(tauri::LogicalSize::new(1280.0, 760.0));
                    let _ = w.center();
                } else {
                    // Opens filling the screen (menu bar and Dock stay); the green button or
                    // Window ▸ Zoom gives the 1400×900 window back.
                    let _ = w.maximize();
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start Tasklanes");
    app.run(move |app, ev| match ev {
        // Quit from the Dock, or the last window closing by some other path: ask the page too.
        // (request_quit hands the question to the page; when it can't, the exit goes ahead.)
        RunEvent::ExitRequested {
            api, code: None, ..
        } if request_quit(app) => api.prevent_exit(),
        RunEvent::Exit => svc.shutdown(), // hang up every terminal's programs
        _ => {}
    });
}
