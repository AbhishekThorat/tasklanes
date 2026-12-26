//! Everything the desktop app does, as plain Rust calls: the engine plus terminals. The Tauri
//! commands are one-line wrappers over this, so the tests drive the same code the app runs.
use crate::deps::{deps_info, DepsInfo};
use crate::engine::{
    now_ms, CancelResult, DirtyClone, DoneCheck, DoneOpts, DoneResult, Engine, HistoryEntry,
    NewTask, PatchMode, RepoPatch, RepoStatus, Task,
};
use crate::error::Result;
use crate::skills::{self, Skill};
use crate::term::{Sink, TermInfo, TermOpts, Terminals};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    pub name: String,
    pub base: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub id: String,
    pub title: String,
    pub branch: String,
    pub folder: PathBuf,
    pub owned: bool,
    pub repos: Vec<String>,
    pub created_at: String,
    pub description: Option<String>,
    /// A folder the user chose to work in, if any.
    pub cwd: Option<PathBuf>,
    /// Where new terminals start.
    pub start_dir: PathBuf,
    pub terms: Vec<TermInfo>,
    pub parked: bool,
    /// Time since the task was made, less parked time.
    pub open_ms: u64,
    /// Time a program in its terminals was working (counted while the app runs).
    pub work_ms: u64,
    pub summary: Option<String>,
    pub summary_at: Option<String>,
    /// The command "Resume with agent" runs: the user's template for the agent's session.
    pub resume: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub home: PathBuf,
    pub workspace: Option<PathBuf>,
    pub repos: Vec<RepoInfo>,
    pub tasks: Vec<TaskView>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RepoView {
    #[serde(flatten)]
    pub status: RepoStatus,
    pub deps: Option<DepsInfo>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Created {
    pub task: Task,
    pub term: Option<TermInfo>,
}

pub struct Service {
    pub engine: Engine,
    pub terms: Terminals,
    last_flush: Mutex<Instant>,
}

/// How often counted working time is written to the registry (also on park and quit).
pub const FLUSH_EVERY: Duration = Duration::from_secs(30);

impl Service {
    /// Also writes the built-in skill, so it's there for the first drag.
    pub fn new(engine: Engine, opts: TermOpts) -> Self {
        let _ = skills::ensure_builtin(&engine.home);
        Service {
            engine,
            terms: Terminals::new(opts),
            last_flush: Mutex::new(Instant::now()),
        }
    }

    /// Writes the working time counted so far to the registry.
    pub fn flush_work(&self) -> Result<()> {
        *self.last_flush.lock().unwrap() = Instant::now();
        let work = self.terms.take_work();
        if let Err(e) = self.engine.add_work(&work) {
            // Not saved: count it again next time rather than lose it.
            self.terms.restore_work(&work);
            return Err(e);
        }
        Ok(())
    }

    pub fn state(&self) -> Result<State> {
        if self.last_flush.lock().unwrap().elapsed() >= FLUSH_EVERY {
            let _ = self.flush_work();
        }
        let reg = self.engine.load()?;
        let agents = crate::agents::Agents::load(&self.engine.home);
        let now = now_ms();
        Ok(State {
            home: self.engine.home.clone(),
            workspace: reg.workspace.clone(),
            repos: reg
                .repos
                .iter()
                .map(|r| RepoInfo {
                    name: r.name.clone(),
                    base: r.base.clone(),
                })
                .collect(),
            tasks: reg
                .tasks
                .iter()
                .map(|t| TaskView {
                    id: t.id.clone(),
                    title: t.title.clone(),
                    branch: t.branch.clone(),
                    folder: t.folder.clone(),
                    owned: t.owned,
                    repos: t.repos.iter().map(|r| r.repo.clone()).collect(),
                    created_at: t.created_at.clone(),
                    description: t.description.clone(),
                    cwd: t.cwd.clone(),
                    start_dir: Engine::start_dir(&reg, t),
                    terms: self.terms.list(&t.id),
                    parked: t.parked,
                    open_ms: t.open_ms(now),
                    work_ms: t.work_ms + self.terms.pending_work(&t.id),
                    summary: t.summary.clone(),
                    summary_at: t.summary_at.clone(),
                    resume: t.agent.as_ref().and_then(|a| agents.command(a)),
                })
                .collect(),
        })
    }

    /// Creates the task and, unless told not to, opens its first terminal.
    pub fn create_task(&self, opts: &NewTask, open_terminal: bool) -> Result<Created> {
        let task = self.engine.new_task(opts)?;
        let term = if open_terminal {
            Some(self.open_term(&task.id)?)
        } else {
            None
        };
        Ok(Created { task, term })
    }

    /// A new terminal in the task's start folder (see `Engine::start_dir`).
    pub fn open_term(&self, task_id: &str) -> Result<TermInfo> {
        let reg = self.engine.load()?;
        let t = reg
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .ok_or_else(|| crate::error::err("NO_TASK", format!("unknown task: {task_id}")))?;
        self.terms.open(&t.id, &Engine::start_dir(&reg, t))
    }

    /// "Work in a folder" (None: back to the default start folder). Open terminals stay where
    /// they are; new ones start there.
    pub fn set_task_cwd(&self, task_id: &str, dir: Option<&Path>) -> Result<Task> {
        self.engine.set_task_cwd(task_id, dir)
    }

    /// Park: close the task's terminals (stopping what runs in them) and set it aside. Its
    /// worktrees, branches and files stay as they are.
    pub fn park(&self, task_id: &str) -> Result<()> {
        self.engine.set_parked(task_id, true)?;
        self.terms.close_task(task_id);
        let _ = self.flush_work();
        Ok(())
    }

    /// See `Engine::move_task`.
    pub fn move_task(&self, task_id: &str, anchor: &str, after: bool) -> Result<()> {
        self.engine.move_task(task_id, anchor, after)
    }

    /// A terminal in one of the task's worktrees. Like any terminal, it resumes a parked task.
    pub fn open_term_in(&self, task_id: &str, repo: &str) -> Result<TermInfo> {
        let reg = self.engine.load()?;
        let t = reg
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .ok_or_else(|| crate::error::err("NO_TASK", format!("unknown task: {task_id}")))?;
        let tr = t.repos.iter().find(|r| r.repo == repo).ok_or_else(|| {
            crate::error::err("NO_REPO", format!("{repo} is not in task {task_id}"))
        })?;
        if t.parked {
            self.engine.set_parked(task_id, false)?;
        }
        self.terms.open(&t.id, &tr.folder)
    }

    /// Resume a parked task with a fresh terminal in its start folder.
    pub fn resume(&self, task_id: &str) -> Result<TermInfo> {
        self.engine.set_parked(task_id, false)?;
        self.open_term(task_id)
    }

    /// See `Engine::adopt_worktrees`.
    pub fn adopt_worktrees(&self) -> Result<Vec<(String, String)>> {
        self.engine.adopt_worktrees()
    }

    pub fn skills(&self) -> Vec<Skill> {
        skills::list(&self.engine.home)
    }

    /// Main clones with uncommitted changes, reported only while tasks exist (that's when
    /// changes there are likely a harness editing outside its worktree).
    pub fn dirty_clones(&self) -> Result<Vec<DirtyClone>> {
        if self.engine.load()?.tasks.is_empty() {
            return Ok(vec![]);
        }
        self.engine.dirty_clones()
    }

    pub fn attach(&self, term_id: &str, sink: Sink) -> Result<u64> {
        self.terms.attach(term_id, sink)
    }

    pub fn repos(&self, task_id: &str) -> Result<Vec<RepoView>> {
        Ok(self
            .engine
            .status_cached(task_id)?
            .into_iter()
            .map(|s| {
                let deps = deps_info(&s.folder);
                RepoView { status: s, deps }
            })
            .collect())
    }

    pub fn add_repo(&self, task_id: &str, repo: &str) -> Result<()> {
        self.engine.add_repo(task_id, repo).map(|_| ())
    }

    pub fn remove_repo(&self, task_id: &str, repo: &str) -> Result<()> {
        self.engine.remove_repo(task_id, repo)
    }

    pub fn diff(&self, task_id: &str, mode: &str, repo: Option<&str>) -> Result<Vec<RepoPatch>> {
        let mode: PatchMode = mode.parse()?;
        self.engine.patch_cached(task_id, mode, repo)
    }

    /// Fetches the base of each repo in the task (see `Engine::sync_task`). The page calls this
    /// after drawing from `repos`/`diff`, so a slow or dead network never holds the screen.
    pub fn sync(&self, task_id: &str, force: bool) -> Result<bool> {
        self.engine.sync_task(task_id, force, &|_| {})
    }

    pub fn done_check(&self, task_id: &str) -> Result<DoneCheck> {
        self.engine.done_check(task_id)
    }

    /// Checks first, so a refusal leaves the task's terminals running. Then hangs them up, waits
    /// briefly for their programs to let go of the folder, and finishes the task.
    pub fn done(&self, task_id: &str, opts: DoneOpts) -> Result<DoneResult> {
        self.done_with(task_id, opts, &|_| {})
    }

    /// `done`, reporting each step as it starts.
    pub fn done_with(
        &self,
        task_id: &str,
        opts: DoneOpts,
        progress: &(dyn Fn(&str) + Sync),
    ) -> Result<DoneResult> {
        self.engine.sync_task(task_id, true, progress)?;
        let chk = self.engine.done_check_cached(task_id)?;
        if !chk.risks.is_empty() && !opts.force {
            return self.engine.done_after_sync(task_id, opts, progress); // the engine's own refusal, nothing touched
        }
        if !chk.leftovers.is_empty() && opts.leftovers.is_none() {
            return self.engine.done_after_sync(task_id, opts, progress);
        }
        progress("Closing terminals");
        let pids: Vec<i32> = self.terms.list(task_id).iter().map(|t| t.pid).collect();
        self.terms.close_task(task_id);
        wait_gone(&pids, Duration::from_secs(3));
        // Save the last seconds of working time while the task still exists, for its history.
        let _ = self.flush_work();
        self.engine.done_after_sync(task_id, opts, progress)
    }

    /// Cancel: hang up the task's terminals, wait briefly for their programs to let go of the
    /// folders, then remove everything the task made (see `Engine::cancel`).
    pub fn cancel(&self, task_id: &str) -> Result<CancelResult> {
        self.engine.get_task(task_id)?;
        let pids: Vec<i32> = self.terms.list(task_id).iter().map(|t| t.pid).collect();
        self.terms.close_task(task_id);
        wait_gone(&pids, Duration::from_secs(3));
        let _ = self.flush_work();
        self.engine.cancel(task_id)
    }

    /// Finished tasks, newest first (see `Engine::history`).
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        self.engine.history()
    }

    pub fn clear_history(&self) -> Result<()> {
        self.engine.clear_history()
    }

    pub fn shutdown(&self) {
        self.terms.close_all();
        let _ = self.flush_work();
    }
}

fn wait_gone(pids: &[i32], max: Duration) {
    let end = Instant::now() + max;
    // SAFETY: signal 0 only checks existence.
    let alive = |p: i32| p > 0 && unsafe { libc::kill(p, 0) } == 0;
    while Instant::now() < end && pids.iter().any(|&p| alive(p)) {
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The folder holding the `tl` CLI next to the running binary, if there is one.
pub fn bin_dir_with_ts(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    if dir.join("tl").is_file() {
        Some(dir.to_path_buf())
    } else {
        None
    }
}
