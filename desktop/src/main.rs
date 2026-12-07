//! Task Switcher desktop app. Every command is a thin wrapper over `ts_core::service::Service`,
//! which the core tests drive directly. No server, no ports: the page talks to Rust over Tauri's
//! IPC, and terminal output streams over a channel per view.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::{Manager, RunEvent, State};
use tauri_plugin_dialog::DialogExt;
use ts_core::engine::{
    CancelResult, DirtyClone, DoneCheck, DoneOpts, DoneResult, Engine, InitOpts, Leftovers,
    NewTask, RepoPatch,
};
use ts_core::error::{err, TsError};
use ts_core::service::{bin_dir_with_ts, Created, RepoView, Service, State as AppState};
use ts_core::skills::Skill;
use ts_core::term::{TermInfo, TermOpts};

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
async fn open_term(s: State<'_, Svc>, task_id: String) -> R<TermInfo> {
    let s = s.inner().clone();
    blocking(move || s.open_term(&task_id)).await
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
async fn add_repo(s: State<'_, Svc>, task_id: String, repo: String) -> R<()> {
    let s = s.inner().clone();
    blocking(move || s.add_repo(&task_id, &repo)).await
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
    s: State<'_, Svc>,
    task_id: String,
    force: bool,
    leftovers: Option<Leftovers>,
) -> R<DoneResult> {
    let s = s.inner().clone();
    blocking(move || s.done(&task_id, DoneOpts { force, leftovers })).await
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
        let _ = ts_core::skills::ensure_builtin(&s.engine.home);
        std::process::Command::new("open")
            .arg(ts_core::skills::skills_dir(&s.engine.home))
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

/// Debug builds only: TS_SMOKE=1 makes the page drive itself through every flow (see ui/smoke.js).
#[tauri::command]
fn smoke_mode() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("TS_SMOKE").ok().filter(|s| !s.is_empty())
    } else {
        None
    }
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
        .invoke_handler(tauri::generate_handler![
            state,
            create_task,
            open_term,
            close_term,
            term_attach,
            term_detach,
            term_input,
            term_resize,
            repos,
            add_repo,
            remove_repo,
            diff,
            done_check,
            done,
            init_workspace,
            pick_folder,
            reveal,
            cancel,
            set_task_cwd,
            skills,
            reveal_skills,
            dirty_clones,
            debug_log,
            smoke_mode
        ])
        .setup(|app| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("Task Switcher");
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start Task Switcher");
    app.run(move |_, ev| {
        if let RunEvent::Exit = ev {
            svc.shutdown(); // hang up every terminal's programs
        }
    });
}
