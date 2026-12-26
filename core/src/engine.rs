//! Tasklanes engine (v5). A task is a folder you work in with any harness. It may hold git
//! worktrees (one per repo, all on the task's branch) or none at all.
//!
//! - Scratch task: the tool makes `<home>/tasks/<id>/` and owns it.
//! - Folder task: the user points it at an existing folder; the tool never deletes that folder.
//!
//! `done` refuses while anything in git is uncommitted or unpushed (unless forced, which saves it
//! all in git) and, for a folder the tool owns, while files outside git remain (the caller picks
//! archive or delete). See plans/TASK_SWITCHER_PLAN.md.
use crate::agents::{AgentSession, Agents};
use crate::error::{err, Result};
use crate::git::{
    detect_base, fetch_base, git, git_ok, git_raw, ref_exists, snapshot_tree, validate_branch,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const REGISTRY_VERSION: u32 = 3;
pub const DEFAULT_KEEP: [&str; 3] = [
    "CLAUDE.local.md",
    "AGENTS.local.md",
    ".claude/settings.local.json",
];

/// Per-clone agent files that aren't committed (personal instructions, "always allow"
/// permissions). Always symlinked from the main clone into each worktree, like `envLinks`, so
/// every task's harness sees them.
pub const AGENT_LINKS: [&str; 3] = DEFAULT_KEEP;

/// Everything symlinked into a worktree of this repo.
fn links(cfg: &RepoCfg) -> impl Iterator<Item = &str> {
    let extra = AGENT_LINKS
        .iter()
        .copied()
        .filter(move |a| !cfg.env_links.iter().any(|l| l == a));
    cfg.env_links.iter().map(String::as_str).chain(extra)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RepoCfg {
    pub name: String,
    pub path: PathBuf,
    /// Branch tasks start from, e.g. main or next (per repo).
    pub base: String,
    /// Files symlinked from the workspace repo into each worktree.
    pub env_links: Vec<String>,
    /// Ignored files worth saving when a worktree is removed.
    pub keep: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRepo {
    pub repo: String,
    pub folder: PathBuf,
    pub created_branch: bool,
    /// Set by `tl add-repo --base`; otherwise the base is worked out each time (`Engine::task_base`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    /// Used by every repo of the task; assigned up front so repos can be added later.
    pub branch: String,
    pub folder: PathBuf,
    /// true: a scratch folder the tool made and may delete. false: the user's folder, never deleted.
    pub owned: bool,
    pub repos: Vec<TaskRepo>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A folder the user chose to work in ("work in a folder"); terminals start there. Never
    /// deleted by the tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Parked: set aside with its terminals closed; worktrees, branches and files stay.
    #[serde(default, skip_serializing_if = "is_false")]
    pub parked: bool,
    /// When the task was last parked (ms since the epoch); None while it isn't parked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_since: Option<u64>,
    /// Parked time of earlier parked spells, left out of the task's open time.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub parked_ms: u64,
    /// Time a program in one of the task's terminals was producing output (the app counts it).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub work_ms: u64,
    /// A few lines from the agent (`tl summary`): what the task is doing, what's done, what's left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_at: Option<String>,
    /// Which agent wrote the summary, and its session: the resume command is built from the
    /// user's template for that agent (see `agents`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentSession>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Most lines and characters `tl summary` takes: it is a glance, not a report.
pub const SUMMARY_LINES: usize = 5;
pub const SUMMARY_CHARS: usize = 600;

impl Task {
    /// Time since the task was made, less the time it spent parked.
    pub fn open_ms(&self, now: u64) -> u64 {
        let Some(start) = parse_iso_ms(&self.created_at) else {
            return 0;
        };
        let parked_now = self.parked_since.map_or(0, |p| now.saturating_sub(p));
        now.saturating_sub(start)
            .saturating_sub(self.parked_ms)
            .saturating_sub(parked_now)
    }
}

/// "3h 20m", "12m", "45s".
pub fn fmt_dur(ms: u64) -> String {
    let s = ms / 1000;
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    }
}

/// Tidies a summary and refuses one that is too long to glance at.
pub fn clean_summary(text: &str) -> Result<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return Err(err("USAGE", "the summary is empty"));
    }
    let out = lines.join("\n");
    if lines.len() > SUMMARY_LINES || out.chars().count() > SUMMARY_CHARS {
        return Err(err(
            "TOO_LONG",
            format!(
                "keep the summary to {SUMMARY_LINES} lines and {SUMMARY_CHARS} characters (this one: {} lines, {} characters)",
                lines.len(),
                out.chars().count()
            ),
        ));
    }
    Ok(out)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    pub version: u32,
    pub workspace: Option<PathBuf>,
    pub tasks_root: PathBuf,
    pub repos: Vec<RepoCfg>,
    pub tasks: Vec<Task>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RepoStatus {
    pub repo: String,
    pub folder: PathBuf,
    pub branch: String,
    pub head: String,
    /// The branch `ahead`, `behind` and the diff are measured against.
    pub base: String,
    pub ahead: u64,
    pub behind: u64,
    /// Commits that exist only locally (not on any remote branch or base).
    pub unpushed: u64,
    /// Porcelain lines: staged, unstaged and untracked (not ignored).
    pub dirty: Vec<String>,
    pub last_commit: String,
    /// Commit date (ISO 8601) of the ref `base` is measured against; how old that copy is.
    pub base_date: Option<String>,
    /// Unix seconds of the last successful `git fetch` of the base; None if never fetched by us.
    pub fetched_at: Option<u64>,
    /// Why the latest fetch of the base failed (first line of git's stderr). None when it worked.
    pub fetch_error: Option<String>,
}

/// What the last fetch of one repo's base did. Kept on disk because the app and `tl` are
/// separate processes that must share one throttle.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct FetchState {
    attempted_at: u64,
    fetched_at: Option<u64>,
    error: Option<String>,
}

const FETCH_MIN_GAP: u64 = 120;
const FETCH_LIMIT: Duration = Duration::from_secs(15);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Risk {
    pub repo: String,
    pub why: String,
}

/// What `done` would refuse over, computed without changing anything.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DoneCheck {
    pub folder: PathBuf,
    pub owned: bool,
    /// Per repo: uncommitted or unpushed work. Needs `force`.
    pub risks: Vec<Risk>,
    /// Entries of an owned task folder that are not worktrees. Need a choice: archive or delete.
    pub leftovers: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Leftovers {
    Archive,
    Delete,
}

#[derive(Deserialize, Clone, Copy, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DoneOpts {
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub leftovers: Option<Leftovers>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoneRepo {
    pub repo: String,
    /// "deleted" or "kept".
    pub branch: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safety_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<PathBuf>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DoneResult {
    pub repos: Vec<DoneRepo>,
    pub folder: PathBuf,
    /// false for a folder task: the user's folder stays.
    pub folder_removed: bool,
    /// Where leftovers were moved, if archived.
    pub archived: Option<PathBuf>,
    /// Leftover names that were deleted, if deleted.
    pub deleted: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct NewTask {
    pub title: String,
    pub description: Option<String>,
    pub repos: Vec<String>,
    pub branch: Option<String>,
    /// An existing folder to work in; None makes a scratch folder.
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct InitOpts {
    /// One base for every repo (key "*") or per repo; repos not named get their detected base.
    pub base: BTreeMap<String, String>,
    pub env_links: Option<Vec<String>>,
    pub keep: Option<Vec<String>>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PatchMode {
    All,
    Committed,
    Uncommitted,
}

impl std::str::FromStr for PatchMode {
    type Err = crate::error::TsError;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "all" => Ok(PatchMode::All),
            "committed" => Ok(PatchMode::Committed),
            "uncommitted" => Ok(PatchMode::Uncommitted),
            _ => Err(err(
                "BAD_MODE",
                format!("unknown mode: {s} (all, committed or uncommitted)"),
            )),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct RepoPatch {
    pub repo: String,
    pub patch: String,
}

/// What `cancel` removed.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CancelResult {
    /// Repos whose worktree was removed.
    pub repos: Vec<String>,
    /// Local task branches deleted (the tool's own; remote branches are never touched).
    pub branches_deleted: Vec<String>,
    pub folder: PathBuf,
    pub folder_removed: bool,
}

/// One finished task, as kept in `<home>/history.jsonl` (one JSON object per line). Local only:
/// nothing here ever leaves the machine.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The agent's last `tl summary`, if it wrote one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// "done" or "cancelled".
    pub outcome: String,
    pub branch: String,
    /// Repos the task still had when it ended.
    #[serde(default)]
    pub repos: Vec<String>,
    pub created_at: String,
    pub ended_at: String,
    /// Time from creation to end, less parked time.
    pub open_ms: u64,
    /// Time a program in its terminals was working.
    pub work_ms: u64,
}

impl HistoryEntry {
    fn of(task: &Task, outcome: &str, now: u64) -> Self {
        HistoryEntry {
            id: task.id.clone(),
            title: task.title.clone(),
            description: task.description.clone(),
            summary: task.summary.clone(),
            outcome: outcome.into(),
            branch: task.branch.clone(),
            repos: task.repos.iter().map(|r| r.repo.clone()).collect(),
            created_at: task.created_at.clone(),
            ended_at: iso_at(now),
            open_ms: task.open_ms(now),
            work_ms: task.work_ms,
        }
    }
}

/// A workspace clone with uncommitted changes: work that should have gone into a task worktree.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DirtyClone {
    pub repo: String,
    pub path: PathBuf,
    pub changes: usize,
}

/// Name of the folder inside the workspace that holds task folders (and so their worktrees).
pub const WS_TASKS: &str = ".tasks";

pub fn is_uuid(s: &str) -> bool {
    uuid::Uuid::parse_str(s)
        .map(|u| u.hyphenated().to_string() == s)
        .unwrap_or(false)
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let t: String = out.trim_matches('-').chars().take(40).collect();
    let t = t.trim_end_matches('-').to_string();
    if t.is_empty() {
        "task".into()
    } else {
        t
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Reads back what `now_iso` writes (`YYYY-MM-DDTHH:MM:SS[.mmm]Z`), as ms since the epoch.
pub fn parse_iso_ms(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.splitn(3, ':').map(|x| x.parse::<i64>().ok());
    let (h, mi, se) = (t.next()??, t.next()??, t.next()??);
    let ms: i64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    // Howard Hinnant's days_from_civil.
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total = ((days * 86_400 + h * 3600 + mi * 60 + se) * 1000) + ms;
    u64::try_from(total).ok()
}

/// UTC ISO-8601 timestamp without a date library.
pub fn now_iso() -> String {
    iso_at(now_ms())
}

/// `ms` since the epoch as UTC ISO-8601 (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
pub fn iso_at(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms % 1000
    )
}

fn alive(pid: i32) -> bool {
    // SAFETY: kill with signal 0 only checks for existence and permission.
    unsafe {
        libc::kill(pid, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

fn mkdir_private(p: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)?;
    Ok(())
}

fn write_private(p: &Path, data: &[u8]) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(data)?;
    f.sync_all()?;
    Ok(())
}

/// A clone, not a linked worktree (whose `.git` is a file): linked worktrees share their clone's
/// `git worktree list`, so registering one as a repo would adopt the clone's worktrees twice.
fn is_main_clone(p: &Path) -> bool {
    p.join(".git").is_dir()
}

/// Branches a task branch may sit on besides its repo's configured base.
const LONG_LIVED: [&str; 6] = [
    "main",
    "master",
    "develop",
    "candidate",
    "release",
    "staging",
];

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Copy a file, folder or symlink (as a link) recursively.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let md = fs::symlink_metadata(from)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if md.file_type().is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else if md.is_dir() {
        fs::create_dir_all(to)?;
        for ent in fs::read_dir(from)? {
            let ent = ent?;
            copy_tree(&ent.path(), &to.join(ent.file_name()))?;
        }
    } else {
        fs::copy(from, to)?;
    }
    Ok(())
}

/// Move an entry, falling back to copy + delete across filesystems.
fn move_tree(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            copy_tree(from, to)?;
            remove_tree(from)
        }
        Err(e) => Err(e.into()),
    }
}

/// Deletes a file, a link (never its target) or a folder.
fn remove_tree(p: &Path) -> Result<()> {
    let md = fs::symlink_metadata(p)?;
    if md.is_dir() {
        fs::remove_dir_all(p)?
    } else {
        fs::remove_file(p)?
    }
    Ok(())
}

/// `<workspace>/.tasks` holds task folders. Its `.gitignore` keeps it out of git if the
/// workspace root is itself a repo.
fn prepare_ws_tasks(dir: &Path) -> Result<()> {
    mkdir_private(dir)?;
    let gi = dir.join(".gitignore");
    if !exists(&gi) {
        fs::write(
            &gi,
            "# Tasklanes: task folders and their git worktrees.\n*\n",
        )?;
    }
    Ok(())
}

/// After a task folder inside `<workspace>/.tasks` goes, remove `.tasks` too if nothing else is
/// left in it, so a workspace without tasks is as it was.
fn tidy_ws_tasks(task_folder: &Path) {
    let Some(dir) = task_folder
        .parent()
        .filter(|p| p.file_name() == Some(WS_TASKS.as_ref()))
    else {
        return;
    };
    let rest: Vec<String> = sorted_names(dir)
        .into_iter()
        .filter(|n| n != ".gitignore")
        .collect();
    if rest.is_empty() {
        let _ = fs::remove_file(dir.join(".gitignore"));
        let _ = fs::remove_dir(dir);
    }
}

/// Copy the files worth keeping (e.g. CLAUDE.local.md) out of a folder before it is deleted.
fn save_keep(folder: &Path, keep: &[String], dest: &Path) -> Result<Vec<String>> {
    let mut saved = vec![];
    for p in keep {
        let src = folder.join(p);
        // Symlinks are the shared files linked in from the main clone: nothing to save.
        if !exists(&src) || fs::symlink_metadata(&src).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        copy_tree(&src, &dest.join(p))?;
        saved.push(p.clone());
    }
    Ok(saved)
}

/// `p` with its nearest existing folder made canonical and the rest kept as written.
fn resolve_dirs(p: &Path) -> PathBuf {
    let mut tail = vec![];
    let mut cur = p;
    loop {
        if cur.is_dir() {
            if let Ok(c) = fs::canonicalize(cur) {
                return tail.iter().rev().fold(c, |acc, x| acc.join(x));
            }
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

fn sorted_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub struct Engine {
    pub home: PathBuf,
}

impl Engine {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        let home: PathBuf = home.into();
        let home = if home.is_absolute() {
            home
        } else {
            std::env::current_dir().unwrap_or_default().join(home)
        };
        Engine { home }
    }

    /// TL_HOME, else ~/.tasklanes (or ~/.task-switcher, the pre-rename home, if only that
    /// exists: its registry holds absolute paths, so it's used in place rather than moved).
    pub fn from_env() -> Self {
        match std::env::var_os("TL_HOME") {
            Some(h) if !h.is_empty() => Engine::new(PathBuf::from(h)),
            _ => {
                let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
                let (new, old) = (home.join(".tasklanes"), home.join(".task-switcher"));
                Engine::new(if !new.exists() && old.join("registry.json").is_file() {
                    old
                } else {
                    new
                })
            }
        }
    }

    pub fn reg_path(&self) -> PathBuf {
        self.home.join("registry.json")
    }

    /// Finished tasks, one JSON line each. Kept in the home rather than the workspace's `.tasks`,
    /// which goes when its last task does.
    pub fn history_path(&self) -> PathBuf {
        self.home.join("history.jsonl")
    }

    /// Appends one finished task to the history. A task that ended must stay ended, so callers
    /// ignore a failure here rather than report the Done or Cancel as failed.
    fn record_history(&self, entry: &HistoryEntry) -> Result<()> {
        mkdir_private(&self.home)?;
        let mut line = serde_json::to_vec(entry).map_err(|e| err("IO", e.to_string()))?;
        line.push(b'\n');
        let mut f = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(self.history_path())?;
        // One write per line: O_APPEND keeps concurrent writers' lines whole.
        f.write_all(&line)?;
        Ok(())
    }

    /// Finished tasks, newest first. Lines that don't parse (a hand edit, a cut-off write) are
    /// skipped; no history yet is an empty list.
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        let text = match fs::read_to_string(self.history_path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let mut v: Vec<HistoryEntry> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        v.reverse();
        Ok(v)
    }

    /// Forgets the history (deletes the file).
    pub fn clear_history(&self) -> Result<()> {
        match fs::remove_file(self.history_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Removes the task from the registry and records it in the history. The entry is built from
    /// the registry's copy, which has the latest summary and working time.
    fn finish(&self, task: &Task, outcome: &str) -> Result<()> {
        let gone = self.mutate(|r| {
            let i = r.tasks.iter().position(|t| t.id == task.id);
            Ok(i.map(|i| r.tasks.remove(i)))
        })?;
        let mut last = gone.unwrap_or_else(|| task.clone());
        // The repos it ended with; Done/Cancel drop them from the registry one by one.
        last.repos.clone_from(&task.repos);
        let _ = self.record_history(&HistoryEntry::of(&last, outcome, now_ms()));
        Ok(())
    }

    /// Cross-process mutex. The lock dir is built with its pid inside and renamed into place, so a
    /// lock never exists without an owner. Stealing renames a dead owner's lock to a unique
    /// tombstone first, so two stealers can't both win; if the tombstone turns out to be live, it
    /// is put back.
    pub fn with_lock<T>(&self, name: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        mkdir_private(&self.home)?;
        let dir = self.home.join(format!("{name}.lock"));
        let deadline = Instant::now() + Duration::from_secs(120);
        let me = std::process::id() as i32;
        loop {
            let tmp = PathBuf::from(format!("{}.{me}.{}", dir.display(), uuid::Uuid::new_v4()));
            mkdir_private(&tmp)?;
            write_private(&tmp.join("pid"), me.to_string().as_bytes())?;
            match fs::rename(&tmp, &dir) {
                Ok(()) => break,
                Err(e) => {
                    let _ = fs::remove_dir_all(&tmp);
                    if !matches!(
                        e.raw_os_error(),
                        Some(libc::EEXIST | libc::ENOTEMPTY | libc::EPERM)
                    ) {
                        return Err(e.into());
                    }
                }
            }
            let pid: i32 = fs::read_to_string(dir.join("pid"))
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            if pid > 0 && pid != me && !alive(pid) {
                let tomb =
                    PathBuf::from(format!("{}.dead.{}", dir.display(), uuid::Uuid::new_v4()));
                if fs::rename(&dir, &tomb).is_ok() {
                    let got: i32 = fs::read_to_string(tomb.join("pid"))
                        .ok()
                        .and_then(|s| s.trim().parse().ok())
                        .unwrap_or(0);
                    if got == pid {
                        let _ = fs::remove_dir_all(&tomb);
                    } else if fs::rename(&tomb, &dir).is_err() {
                        let _ = fs::remove_dir_all(&tomb);
                    }
                }
                continue;
            }
            if Instant::now() > deadline {
                return Err(err("LOCK", format!("timed out waiting for {name} lock")));
            }
            let jitter = (uuid::Uuid::new_v4().as_u128() % 35) as u64;
            std::thread::sleep(Duration::from_millis(15 + jitter));
        }
        let out = f();
        // rename(2) may replace an EMPTY directory, so deleting the pid file first would open a
        // window where a waiter takes the lock and our rmdir then fails. Move it away atomically.
        let gone = PathBuf::from(format!(
            "{}.released.{}",
            dir.display(),
            uuid::Uuid::new_v4()
        ));
        fs::rename(&dir, &gone)?;
        let _ = fs::remove_dir_all(&gone);
        out
    }

    fn empty_registry(&self) -> Registry {
        Registry {
            version: REGISTRY_VERSION,
            workspace: None,
            tasks_root: self.home.join("tasks"),
            repos: vec![],
            tasks: vec![],
        }
    }

    /// The registry; an empty one if none exists yet (plain tasks need no setup). A version 2
    /// registry (worktree-only tasks) is read as version 3: every task was a scratch folder.
    pub fn load(&self) -> Result<Registry> {
        let text = match fs::read_to_string(self.reg_path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(self.empty_registry()),
            Err(e) => return Err(e.into()),
        };
        let mut v: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
            err(
                "BAD_REGISTRY",
                format!("{}: {e}", self.reg_path().display()),
            )
        })?;
        match v.get("version").and_then(|x| x.as_u64()) {
            Some(3) => {}
            Some(2) => {
                let root = v["tasksRoot"].as_str().unwrap_or_default().to_string();
                if let Some(tasks) = v["tasks"].as_array_mut() {
                    for t in tasks {
                        let id = t["id"].as_str().unwrap_or_default().to_string();
                        t["folder"] = serde_json::Value::String(format!("{root}/{id}"));
                        t["owned"] = serde_json::Value::Bool(true);
                    }
                }
                v["version"] = 3.into();
            }
            other => {
                return Err(err(
                    "OLD_REGISTRY",
                    format!(
                        "registry at {} is version {other:?}; this engine reads 2 and 3",
                        self.reg_path().display()
                    ),
                ))
            }
        }
        self.migrate_resume(&mut v);
        serde_json::from_value(v).map_err(|e| {
            err(
                "BAD_REGISTRY",
                format!("{}: {e}", self.reg_path().display()),
            )
        })
    }

    /// Registries from 0.6 kept a free-form `resume` command. One that a template produces
    /// becomes `agent`; any other is dropped unrun, since it may name any program.
    fn migrate_resume(&self, v: &mut serde_json::Value) {
        let Some(tasks) = v["tasks"].as_array_mut() else {
            return;
        };
        let mut agents = None;
        for t in tasks {
            let Some(cmd) = t.as_object_mut().and_then(|o| o.remove("resume")) else {
                continue;
            };
            if t.get("agent").is_some() {
                continue;
            }
            let agents = agents.get_or_insert_with(|| Agents::load(&self.home));
            if let Some(a) = cmd.as_str().and_then(|c| agents.parse_command(c)) {
                t["agent"] = serde_json::to_value(a).unwrap_or_default();
            }
        }
    }

    fn save(&self, reg: &Registry) -> Result<()> {
        mkdir_private(&self.home)?;
        let tmp = PathBuf::from(format!(
            "{}.{}.{}.tmp",
            self.reg_path().display(),
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let data = serde_json::to_vec_pretty(reg).map_err(|e| err("IO", e.to_string()))?;
        write_private(&tmp, &data)?;
        fs::rename(&tmp, self.reg_path())?;
        Ok(())
    }

    fn mutate<T>(&self, f: impl FnOnce(&mut Registry) -> Result<T>) -> Result<T> {
        self.with_lock("registry", || {
            let mut reg = self.load()?;
            let out = f(&mut reg)?;
            self.save(&reg)?;
            Ok(out)
        })
    }

    fn check_base(dir: &Path, repo: &str, base: &str) -> Result<()> {
        validate_branch(base)?;
        if !ref_exists(dir, &format!("refs/heads/{base}"))
            && !ref_exists(dir, &format!("refs/remotes/origin/{base}"))
        {
            return Err(err(
                "NO_BASE",
                format!("{repo}: base branch {base} exists neither locally nor on origin"),
            ));
        }
        Ok(())
    }

    /// Attach a workspace: every git repo directly inside it becomes available to tasks.
    /// Choosing the same workspace again re-scans it (new repos appear; settings of known repos
    /// stay). Switching to another one is refused while any task has worktrees in the current one.
    pub fn init(&self, workspace: &Path, opts: &InitOpts) -> Result<Registry> {
        let ws = fs::canonicalize(workspace).map_err(|_| {
            err(
                "NO_FOLDER",
                format!("no such folder: {}", workspace.display()),
            )
        })?;
        let mut names: Vec<String> = fs::read_dir(&ws)?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name() != WS_TASKS && e.path().is_dir() && is_main_clone(&e.path()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let prev = self.load()?;
        let same = prev.workspace.as_deref() == Some(ws.as_path());
        let mut repos = vec![];
        for name in names {
            let p = ws.join(&name);
            if let Some(known) = prev
                .repos
                .iter()
                .find(|r| same && r.name == name && opts.base.is_empty())
            {
                repos.push(known.clone());
                continue;
            }
            let base = opts
                .base
                .get(&name)
                .or_else(|| opts.base.get("*"))
                .cloned()
                .unwrap_or_else(|| detect_base(&p));
            Self::check_base(&p, &name, &base)?;
            repos.push(RepoCfg {
                name,
                path: p,
                base,
                env_links: opts
                    .env_links
                    .clone()
                    .unwrap_or_else(|| vec![".env.local".into()]),
                keep: opts
                    .keep
                    .clone()
                    .unwrap_or_else(|| DEFAULT_KEEP.iter().map(|s| s.to_string()).collect()),
            });
        }
        let reg = self.mutate(|reg| {
            if let Some(cur) = reg.workspace.as_ref().filter(|c| **c != ws) {
                let busy: Vec<&str> = reg.tasks.iter().filter(|t| !t.repos.is_empty()).map(|t| t.title.as_str()).collect();
                if !busy.is_empty() {
                    return Err(err(
                        "WORKSPACE_IN_USE",
                        format!(
                            "tasks have worktrees in {}: {}. Finish or cancel them before switching workspace.",
                            cur.display(),
                            busy.join(", ")
                        ),
                    ));
                }
            }
            // Repos still used by a task stay known even if their folder has gone.
            let mut keep: Vec<RepoCfg> =
                reg.repos.iter().filter(|r| !repos.iter().any(|n| n.name == r.name) && reg.tasks.iter().any(|t| t.repos.iter().any(|x| x.repo == r.name))).cloned().collect();
            repos.append(&mut keep);
            repos.sort_by(|a, b| a.name.cmp(&b.name));
            reg.workspace = Some(ws.clone());
            reg.repos = repos;
            Ok(reg.clone())
        })?;
        mkdir_private(&reg.tasks_root)?;
        Ok(reg)
    }

    /// Workspace clones with uncommitted changes. While tasks are open, work belongs in their
    /// worktrees; changes here usually mean a harness edited the main clone by mistake.
    pub fn dirty_clones(&self) -> Result<Vec<DirtyClone>> {
        let reg = self.load()?;
        let mut out = vec![];
        for r in &reg.repos {
            if !r.path.is_dir() {
                continue;
            }
            let st = git_raw(
                &r.path,
                [
                    "--no-optional-locks",
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--untracked-files=normal",
                ],
            );
            let n = st
                .map(|s| s.split('\0').filter(|l| l.len() > 3).count())
                .unwrap_or(0);
            if n > 0 {
                out.push(DirtyClone {
                    repo: r.name.clone(),
                    path: r.path.clone(),
                    changes: n,
                });
            }
        }
        Ok(out)
    }

    pub fn set_base(&self, repo: &str, base: &str) -> Result<()> {
        let cfg = Self::repo_cfg(&self.load()?, repo)?.clone();
        Self::check_base(&cfg.path, repo, base)?;
        self.mutate(|reg| {
            Self::repo_cfg_mut(reg, repo)?.base = base.to_string();
            Ok(())
        })
    }

    fn repo_cfg<'a>(reg: &'a Registry, name: &str) -> Result<&'a RepoCfg> {
        reg.repos
            .iter()
            .find(|r| r.name == name)
            .ok_or_else(|| err("NO_REPO", format!("unknown repo: {name}")))
    }
    fn repo_cfg_mut<'a>(reg: &'a mut Registry, name: &str) -> Result<&'a mut RepoCfg> {
        reg.repos
            .iter_mut()
            .find(|r| r.name == name)
            .ok_or_else(|| err("NO_REPO", format!("unknown repo: {name}")))
    }
    fn task<'a>(reg: &'a Registry, id: &str) -> Result<&'a Task> {
        reg.tasks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| err("NO_TASK", format!("unknown task: {id}")))
    }
    fn task_mut<'a>(reg: &'a mut Registry, id: &str) -> Result<&'a mut Task> {
        reg.tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| err("NO_TASK", format!("unknown task: {id}")))
    }

    pub fn get_task(&self, id: &str) -> Result<Task> {
        Ok(Self::task(&self.load()?, id)?.clone())
    }

    /// What tasks are compared against: origin's copy of the base if there is one (it is what PRs
    /// target and is usually newer than the local branch), else the local base branch.
    fn base_ref(cfg: &RepoCfg, branch: &str) -> String {
        let remote = format!("refs/remotes/origin/{branch}");
        if ref_exists(&cfg.path, &remote) {
            remote
        } else {
            format!("refs/heads/{branch}")
        }
    }

    /// (name, ref) a task's repo is measured against. Unless `tl add-repo --base` fixed it: the
    /// long-lived branch the task branch is closest to (fewest ahead, then behind; the repo's base
    /// wins ties), because an agent may move the branch onto another one (e.g. reset to main).
    fn task_base(cfg: &RepoCfg, tr: &TaskRepo) -> (String, String) {
        if let Some(b) = &tr.base {
            return (b.clone(), Self::base_ref(cfg, b));
        }
        let names: Vec<&str> = std::iter::once(cfg.base.as_str())
            .chain(LONG_LIVED.iter().copied().filter(|n| *n != cfg.base))
            .collect();
        let refs: Vec<String> = names
            .iter()
            .flat_map(|n| {
                [
                    format!("refs/remotes/origin/{n}"),
                    format!("refs/heads/{n}"),
                ]
            })
            .collect();
        let have = git(
            &cfg.path,
            ["for-each-ref", "--format=%(refname)"]
                .into_iter()
                .chain(refs.iter().map(String::as_str)),
        )
        .unwrap_or_default();
        let have: Vec<&str> = have.lines().collect();
        let mut best = (
            cfg.base.clone(),
            Self::base_ref(cfg, &cfg.base),
            (u64::MAX, u64::MAX),
        );
        for n in names {
            let remote = format!("refs/remotes/origin/{n}");
            let local = format!("refs/heads/{n}");
            let Some(r) = [remote, local]
                .into_iter()
                .find(|r| have.contains(&r.as_str()))
            else {
                continue;
            };
            let Ok(lr) = git(
                &tr.folder,
                [
                    "rev-list",
                    "--left-right",
                    "--count",
                    &format!("{r}...HEAD"),
                ],
            ) else {
                continue;
            };
            let mut nums = lr.split_whitespace().filter_map(|x| x.parse::<u64>().ok());
            let (Some(behind), Some(ahead)) = (nums.next(), nums.next()) else {
                continue;
            };
            // Behind breaks ties: a branch on main is as far ahead of a develop that contains main.
            if (ahead, behind) < best.2 {
                best = (n.to_string(), r, (ahead, behind));
            }
        }
        (best.0, best.1)
    }

    /// A full id, a unique id prefix (4+ chars) or a branch name; or, without a ref, the task
    /// whose folder contains `cwd` (the innermost one if folders nest).
    pub fn resolve_task(&self, r: Option<&str>, cwd: &Path) -> Result<String> {
        let reg = self.load()?;
        match r {
            Some(r) if !r.is_empty() => {
                let hits: Vec<&Task> = reg
                    .tasks
                    .iter()
                    .filter(|t| t.id == r || t.branch == r || (r.len() >= 4 && t.id.starts_with(r)))
                    .collect();
                if hits.len() != 1 {
                    return Err(err(
                        "NO_TASK",
                        format!("task \"{r}\" matches {} tasks", hits.len()),
                    ));
                }
                Ok(hits[0].id.clone())
            }
            _ => {
                let cwd = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
                reg.tasks
                    .iter()
                    .filter(|t| cwd.starts_with(&t.folder))
                    .max_by_key(|t| t.folder.components().count())
                    .map(|t| t.id.clone())
                    .ok_or_else(|| err("NO_TASK", "not inside a task folder; pass a task id"))
            }
        }
    }

    /// Creates the task, its folder (if scratch) and its worktrees. If any step fails, the
    /// half-made task is rolled back.
    pub fn new_task(&self, opts: &NewTask) -> Result<Task> {
        let id = uuid::Uuid::new_v4().hyphenated().to_string();
        let title = opts.title.trim();
        if title.is_empty() {
            return Err(err("BAD_TITLE", "a task needs a title"));
        }
        let branch = opts
            .branch
            .clone()
            .unwrap_or_else(|| format!("task/{}-{}", slug(title), &id[..6]));
        validate_branch(&branch)?;
        let description = opts
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(String::from);
        let (folder, owned) = match &opts.folder {
            Some(f) => {
                let c = fs::canonicalize(f)
                    .map_err(|_| err("NO_FOLDER", format!("no such folder: {}", f.display())))?;
                if !c.is_dir() {
                    return Err(err("NO_FOLDER", format!("not a folder: {}", c.display())));
                }
                (c, false)
            }
            // With a workspace, a task's folder (and so its worktrees) lives inside it, so a
            // harness started in the workspace can edit them without extra permissions.
            None => match self.load()?.workspace {
                Some(ws) => (
                    ws.join(WS_TASKS)
                        .join(format!("{}-{}", slug(title), &id[..6])),
                    true,
                ),
                None => (self.load()?.tasks_root.join(&id), true),
            },
        };
        if !owned {
            let home = fs::canonicalize(&self.home).unwrap_or_else(|_| self.home.clone());
            if folder.starts_with(&home) {
                return Err(err(
                    "BAD_FOLDER",
                    format!("{} is inside the tool's own folder", folder.display()),
                ));
            }
        }
        self.mutate(|reg| {
            for r in &opts.repos {
                Self::repo_cfg(reg, r)?;
            }
            if reg.tasks.iter().any(|t| t.branch == branch) {
                return Err(err(
                    "BRANCH_TAKEN",
                    format!("branch {branch} already belongs to a task"),
                ));
            }
            if let Some(t) = reg.tasks.iter().find(|t| t.folder == folder) {
                return Err(err(
                    "FOLDER_TAKEN",
                    format!(
                        "{} is already the folder of task \"{}\"",
                        folder.display(),
                        t.title
                    ),
                ));
            }
            reg.tasks.push(Task {
                id: id.clone(),
                title: title.to_string(),
                branch: branch.clone(),
                folder: folder.clone(),
                owned,
                repos: vec![],
                created_at: now_iso(),
                description: description.clone(),
                cwd: None,
                parked: false,
                parked_since: None,
                parked_ms: 0,
                work_ms: 0,
                summary: None,
                summary_at: None,
                agent: None,
            });
            Ok(())
        })?;
        let made = (|| {
            if owned {
                if let Some(parent) = folder
                    .parent()
                    .filter(|p| p.file_name() == Some(WS_TASKS.as_ref()))
                {
                    prepare_ws_tasks(parent)?;
                }
                mkdir_private(&folder)?;
            }
            for r in &opts.repos {
                self.add_repo(&id, r)?;
            }
            Ok(())
        })();
        if let Err(e) = made {
            let _ = self.discard(&id);
            return Err(e);
        }
        self.get_task(&id)
    }

    /// Undo a task that was never handed over (new_task failed midway): its worktrees and new
    /// branches hold nothing yet. A user's folder is left as it was.
    fn discard(&self, id: &str) -> Result<()> {
        let reg = self.load()?;
        let task = Self::task(&reg, id)?.clone();
        for tr in &task.repos {
            let cfg = Self::repo_cfg(&reg, &tr.repo)?;
            let _ = Self::remove_worktree(cfg, &tr.folder, true);
            if tr.created_branch {
                let _ = git(&cfg.path, ["branch", "-D", &task.branch]);
            }
        }
        if task.owned {
            let _ = fs::remove_dir_all(&task.folder);
            tidy_ws_tasks(&task.folder);
        }
        self.mutate(|r| {
            r.tasks.retain(|t| t.id != id);
            Ok(())
        })
    }

    /// Where a task's new terminals start: the first of these that exists: the folder picked
    /// with "Work in folder", a folder task's own folder, the workspace root, the task folder,
    /// and last the user's home (so a moved or deleted folder never stops a terminal opening).
    pub fn start_dir(reg: &Registry, t: &Task) -> PathBuf {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let folder_task = (!t.owned).then_some(&t.folder);
        let candidates = [
            t.cwd.as_ref(),
            folder_task,
            reg.workspace.as_ref(),
            Some(&t.folder),
            home.as_ref(),
        ];
        let found = candidates
            .into_iter()
            .flatten()
            .find(|d| d.is_dir())
            .cloned();
        found.unwrap_or_else(|| PathBuf::from("/"))
    }

    /// "Work in a folder": new terminals of the task start in `dir` (None: back to the default).
    pub fn set_task_cwd(&self, task_id: &str, dir: Option<&Path>) -> Result<Task> {
        let dir = match dir {
            Some(d) => {
                let c = fs::canonicalize(d)
                    .map_err(|_| err("NO_FOLDER", format!("no such folder: {}", d.display())))?;
                if !c.is_dir() {
                    return Err(err("NO_FOLDER", format!("not a folder: {}", c.display())));
                }
                Some(c)
            }
            None => None,
        };
        self.mutate(|r| {
            let t = Self::task_mut(r, task_id)?;
            t.cwd = dir.clone();
            Ok(t.clone())
        })
    }

    pub fn add_repo(&self, task_id: &str, repo: &str) -> Result<TaskRepo> {
        self.add_repo_on(task_id, repo, None)
    }

    /// `base`: the branch a new task branch is cut from and the repo is measured against, instead
    /// of the repo's base.
    pub fn add_repo_on(&self, task_id: &str, repo: &str, base: Option<&str>) -> Result<TaskRepo> {
        if !is_uuid(task_id) {
            return Err(err("NO_TASK", format!("bad task id: {task_id}")));
        }
        let reg = self.load()?;
        let task = Self::task(&reg, task_id)?;
        let cfg = Self::repo_cfg(&reg, repo)?;
        if let Some(b) = base {
            Self::check_base(&cfg.path, repo, b)?;
        }
        if let Some(tr) = task.repos.iter().find(|r| r.repo == repo) {
            if base.is_some() && tr.base.as_deref() != base {
                return self.mutate(|r| {
                    let t = Self::task_mut(r, task_id)?;
                    let x = t.repos.iter_mut().find(|x| x.repo == repo).ok_or_else(|| {
                        err("NO_REPO", format!("{repo} is not in task {task_id}"))
                    })?;
                    x.base = base.map(str::to_string);
                    Ok(x.clone())
                });
            }
            return Ok(tr.clone());
        }
        let folder = task.folder.join(repo);
        if exists(&folder) {
            return Err(err(
                "FOLDER_EXISTS",
                format!("{} already exists in the task folder", folder.display()),
            ));
        }
        let had_branch = ref_exists(&cfg.path, &format!("refs/heads/{}", task.branch));
        let folder_s = folder.as_os_str();
        let res = if had_branch {
            git(
                &cfg.path,
                [
                    std::ffi::OsStr::new("worktree"),
                    "add".as_ref(),
                    folder_s,
                    task.branch.as_ref(),
                ],
            )
        } else {
            let base = Self::base_ref(cfg, base.unwrap_or(&cfg.base));
            git(
                &cfg.path,
                [
                    std::ffi::OsStr::new("worktree"),
                    "add".as_ref(),
                    "--no-track".as_ref(),
                    "-b".as_ref(),
                    task.branch.as_ref(),
                    folder_s,
                    base.as_ref(),
                ],
            )
        };
        if let Err(e) = res {
            if e.message.contains("already checked out")
                || e.message.contains("already used by worktree")
            {
                return Err(err(
                    "BRANCH_IN_USE",
                    format!("{repo}: {} is already checked out elsewhere (the workspace or another worktree)", task.branch),
                ));
            }
            return Err(e);
        }
        Self::link_files(cfg, &folder)?;
        let tr = TaskRepo {
            repo: repo.to_string(),
            folder,
            created_branch: !had_branch,
            base: base.map(str::to_string),
        };
        self.mutate(|r| {
            let t = Self::task_mut(r, task_id)?;
            match t.repos.iter_mut().find(|x| x.repo == repo) {
                // Adopted by a poll while git was still making it: this call knows whether the
                // branch is new, so its record wins.
                Some(x) if x.folder == tr.folder => *x = tr.clone(),
                Some(_) => {}
                None => t.repos.push(tr.clone()),
            }
            Ok(())
        })?;
        Ok(tr)
    }

    /// `.env.local` and the agent files, symlinked from the main clone into a worktree.
    fn link_files(cfg: &RepoCfg, folder: &Path) -> Result<()> {
        for f in links(cfg) {
            let (src, dst) = (cfg.path.join(f), folder.join(f));
            if src.exists() && !exists(&dst) {
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)?; // e.g. .claude/ when the repo doesn't commit one
                }
                std::os::unix::fs::symlink(&src, &dst)?;
            }
        }
        Ok(())
    }

    /// Worktrees on a task's branch that the task doesn't list yet, e.g. made by an agent with
    /// `git worktree add` instead of `tl add-repo`: added to the task, so the app shows them and
    /// Done and Cancel include them. Returns (task id, repo) for each. The branch may have been
    /// made by the agent or not, so it's recorded as not ours: Cancel won't delete it.
    pub fn adopt_worktrees(&self) -> Result<Vec<(String, String)>> {
        let reg = self.load()?;
        if reg.tasks.is_empty() {
            return Ok(vec![]);
        }
        let linked: Vec<&str> = reg
            .repos
            .iter()
            .filter(|c| c.path.is_dir() && !is_main_clone(&c.path))
            .map(|c| c.name.as_str())
            .collect();
        // Registries written before linked worktrees were skipped hold them as repos, and tasks
        // hold a clone's worktree again under their names. Such a repo goes, with those entries,
        // unless some task has a worktree of its own from it.
        let dup = |t: &Task, tr: &TaskRepo| {
            !tr.created_branch
                && t.repos
                    .iter()
                    .any(|k| k.folder == tr.folder && !linked.contains(&k.repo.as_str()))
        };
        let stale: Vec<String> = linked
            .iter()
            .filter(|n| {
                reg.tasks
                    .iter()
                    .all(|t| t.repos.iter().all(|tr| tr.repo != **n || dup(t, tr)))
            })
            .map(|n| n.to_string())
            .collect();
        let mut found: Vec<(String, String, PathBuf)> = vec![];
        for cfg in reg.repos.iter().filter(|c| is_main_clone(&c.path)) {
            let Ok(list) = git(&cfg.path, ["worktree", "list", "--porcelain"]) else {
                continue;
            };
            // Blocks split by blank lines; the first is the main clone, never adopted.
            for block in list.split("\n\n").skip(1) {
                let mut path = None;
                let mut branch = None;
                for l in block.lines() {
                    if let Some(p) = l.strip_prefix("worktree ") {
                        path = Some(PathBuf::from(p));
                    } else if let Some(b) = l.strip_prefix("branch refs/heads/") {
                        branch = Some(b);
                    }
                }
                let (Some(path), Some(branch)) = (path, branch) else {
                    continue;
                };
                let Some(t) = reg.tasks.iter().find(|t| t.branch == branch) else {
                    continue;
                };
                if path.is_dir() && !t.repos.iter().any(|x| x.repo == cfg.name) {
                    found.push((t.id.clone(), cfg.name.clone(), path));
                }
            }
        }
        if found.is_empty() && stale.is_empty() {
            return Ok(vec![]);
        }
        for (_, repo, path) in &found {
            let _ = Self::link_files(Self::repo_cfg(&reg, repo)?, path);
        }
        self.mutate(|r| {
            for t in r.tasks.iter_mut() {
                t.repos.retain(|tr| !stale.contains(&tr.repo));
            }
            r.repos.retain(|c| !stale.contains(&c.name));
            let mut out = vec![];
            for (id, repo, folder) in &found {
                let Some(t) = r.tasks.iter_mut().find(|t| &t.id == id) else {
                    continue;
                };
                if !t.repos.iter().any(|x| &x.repo == repo) {
                    t.repos.push(TaskRepo {
                        repo: repo.clone(),
                        folder: folder.clone(),
                        created_branch: false,
                        base: None,
                    });
                    out.push((id.clone(), repo.clone()));
                }
            }
            Ok(out)
        })
    }

    /// The workspace repo whose main clone holds `path`, if any: what `tl guard` refuses to let an
    /// agent edit. Only the folders are resolved (a file may not exist yet, and a linked
    /// `.env.local` in a worktree must not count as the clone's). The files Tasklanes links into
    /// worktrees (`.env.local`, `CLAUDE.local.md`, …) live in the clone by design, so they're
    /// allowed; so is anything inside a task's folder.
    pub fn main_clone_of(&self, path: &Path) -> Option<String> {
        let reg = self.load().ok()?;
        reg.workspace.as_ref()?;
        let path = resolve_dirs(path);
        if reg.tasks.iter().any(|t| {
            path.starts_with(resolve_dirs(&t.folder))
                || t.repos
                    .iter()
                    .any(|r| path.starts_with(resolve_dirs(&r.folder)))
        }) {
            return None;
        }
        reg.repos.iter().find_map(|cfg| {
            let rel = path.strip_prefix(resolve_dirs(&cfg.path)).ok()?;
            let rel = rel.to_str()?;
            (!links(cfg).any(|l| l == rel)).then(|| cfg.name.clone())
        })
    }

    /// Park (true) or resume (false) a task. Only the flag: closing its terminals is the
    /// caller's job (the CLI has none to close).
    pub fn set_parked(&self, task_id: &str, parked: bool) -> Result<Task> {
        self.mutate(|r| {
            let t = Self::task_mut(r, task_id)?;
            let now = now_ms();
            match (t.parked, parked) {
                (false, true) => t.parked_since = Some(now),
                (true, false) => {
                    // A task parked before times were kept has no start: count none of it.
                    if let Some(p) = t.parked_since.take() {
                        t.parked_ms += now.saturating_sub(p);
                    }
                }
                _ => {}
            }
            t.parked = parked;
            Ok(t.clone())
        })
    }

    /// Moves a task just before `anchor` in the list, or just after it with `after`. The order
    /// is the registry's own, so it lasts as long as the task does (parked or not).
    pub fn move_task(&self, task_id: &str, anchor: &str, after: bool) -> Result<()> {
        self.mutate(|r| {
            // Both must exist before anything moves.
            Self::task_mut(r, anchor)?;
            Self::task_mut(r, task_id)?;
            if task_id == anchor {
                return Ok(());
            }
            let at = |r: &Registry, id: &str| r.tasks.iter().position(|t| t.id == id);
            if let Some(from) = at(r, task_id) {
                let task = r.tasks.remove(from);
                let to = at(r, anchor).map_or(r.tasks.len(), |i| i + usize::from(after));
                r.tasks.insert(to, task);
            }
            Ok(())
        })
    }

    /// Adds working time the app counted, per task id. Tasks gone meanwhile are skipped.
    pub fn add_work(&self, work: &[(String, u64)]) -> Result<()> {
        if work.iter().all(|(_, ms)| *ms == 0) {
            return Ok(());
        }
        self.mutate(|r| {
            for (id, ms) in work {
                if let Some(t) = r.tasks.iter_mut().find(|t| &t.id == id) {
                    t.work_ms += ms;
                }
            }
            Ok(())
        })
    }

    /// The agent's few lines on where the task stands (None clears it).
    pub fn set_summary(&self, task_id: &str, text: Option<&str>) -> Result<Task> {
        let text = text.map(clean_summary).transpose()?;
        self.mutate(|r| {
            let t = Self::task_mut(r, task_id)?;
            t.summary_at = text.as_ref().map(|_| now_iso());
            t.summary = text.clone();
            if text.is_none() {
                t.agent = None;
            }
            Ok(t.clone())
        })
    }

    /// The agent and session the resume command is built from (None forgets them).
    pub fn set_agent(&self, task_id: &str, agent: Option<(&str, &str)>) -> Result<Task> {
        let agent = agent
            .map(|(a, s)| Agents::load(&self.home).check(a, s))
            .transpose()?;
        self.mutate(|r| {
            let t = Self::task_mut(r, task_id)?;
            t.agent = agent.clone();
            Ok(t.clone())
        })
    }

    /// Commits on the task branch that exist only on this machine: on no branch of origin's, not
    /// on its upstream, and not in the local base.
    fn unpushed(cfg: &RepoCfg, branch: &str, base: &str, folder: &Path, head: &str) -> Result<u64> {
        let mut candidates = vec![format!("refs/heads/{base}")];
        if let Ok(up) = git(
            &cfg.path,
            [
                "for-each-ref",
                "--format=%(upstream)",
                &format!("refs/heads/{branch}"),
            ],
        ) {
            if !up.is_empty() {
                candidates.push(up);
            }
        }
        let mut args: Vec<String> = ["rev-list", "--count", head, "--not", "--remotes=origin"]
            .map(String::from)
            .into();
        args.extend(candidates.into_iter().filter(|r| ref_exists(&cfg.path, r)));
        git(folder, &args)?
            .trim()
            .parse()
            .map_err(|_| err("GIT", "bad rev-list count"))
    }

    pub fn repo_status(reg: &Registry, task: &Task, tr: &TaskRepo) -> Result<RepoStatus> {
        let cfg = Self::repo_cfg(reg, &tr.repo)?;
        if !exists(&tr.folder) {
            return Ok(Self::missing_status(cfg, task, tr));
        }
        let (base_name, base) = Self::task_base(cfg, tr);
        let lr = git(
            &tr.folder,
            [
                "rev-list",
                "--left-right",
                "--count",
                &format!("{base}...HEAD"),
            ],
        )?;
        let porcelain = git_raw(
            &tr.folder,
            [
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
            ],
        )?;
        let head = git(&tr.folder, ["rev-parse", "HEAD"])?;
        let last = git(&tr.folder, ["log", "-1", "--format=%s"])?;
        let unpushed = Self::unpushed(cfg, &task.branch, &base_name, &tr.folder, "HEAD")?;
        let mut nums = lr.split_whitespace().map(|n| n.parse::<u64>().unwrap_or(0));
        let (behind, ahead) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0));
        let mut dirty = vec![];
        let parts: Vec<&str> = porcelain.split('\0').filter(|s| !s.is_empty()).collect();
        let mut i = 0;
        while i < parts.len() {
            let p = parts[i];
            if p.starts_with('R') || p.starts_with('C') {
                i += 1; // rename/copy entries carry the source path next
            }
            let file = p.get(3..).unwrap_or("");
            if !links(cfg).any(|l| l == file) {
                dirty.push(p.to_string());
            }
            i += 1;
        }
        Ok(RepoStatus {
            repo: tr.repo.clone(),
            folder: tr.folder.clone(),
            branch: task.branch.clone(),
            head,
            base: base_name,
            ahead,
            behind,
            unpushed,
            dirty,
            last_commit: last,
            base_date: Self::base_date(cfg, &base),
            fetched_at: None,
            fetch_error: None,
        })
    }

    fn base_date(cfg: &RepoCfg, base: &str) -> Option<String> {
        git(&cfg.path, ["log", "-1", "--format=%cI", base])
            .ok()
            .filter(|d| !d.is_empty())
    }

    /// The worktree folder was deleted by hand. The branch still lives in the main clone, so its
    /// state is read from there: Done can still finish, and an unpushed commit still blocks it.
    fn missing_status(cfg: &RepoCfg, task: &Task, tr: &TaskRepo) -> RepoStatus {
        let branch = format!("refs/heads/{}", task.branch);
        let base_name = tr.base.clone().unwrap_or_else(|| cfg.base.clone());
        let base = Self::base_ref(cfg, &base_name);
        let (mut head, mut ahead, mut behind, mut unpushed) = (String::new(), 0, 0, 0);
        if ref_exists(&cfg.path, &branch) {
            head = git(&cfg.path, ["rev-parse", &branch]).unwrap_or_default();
            let lr = git(
                &cfg.path,
                [
                    "rev-list",
                    "--left-right",
                    "--count",
                    &format!("{base}...{branch}"),
                ],
            )
            .unwrap_or_default();
            let mut nums = lr.split_whitespace().map(|n| n.parse::<u64>().unwrap_or(0));
            (behind, ahead) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0));
            // When unsure, count a commit: refusing is safe, losing work is not.
            unpushed =
                Self::unpushed(cfg, &task.branch, &base_name, &cfg.path, &branch).unwrap_or(1);
        }
        RepoStatus {
            repo: tr.repo.clone(),
            folder: tr.folder.clone(),
            branch: task.branch.clone(),
            head,
            base_date: Self::base_date(cfg, &base),
            base: base_name,
            ahead,
            behind,
            unpushed,
            dirty: vec![],
            last_commit: "worktree folder is missing".into(),
            fetched_at: None,
            fetch_error: None,
        }
    }

    fn fetch_path(&self) -> PathBuf {
        self.home.join("fetch.json")
    }

    fn fetch_states(&self) -> BTreeMap<String, BTreeMap<String, FetchState>> {
        fs::read_to_string(self.fetch_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Fetch `origin/<base>` into the main clone (worktrees share its refs, so one fetch serves
    /// every task on the repo). Never fails: a failure is recorded and the old ref stays in use.
    /// Skipped within FETCH_MIN_GAP of the last attempt unless `force`. Returns whether it ran.
    fn sync_base(
        &self,
        cfg: &RepoCfg,
        base: &str,
        force: bool,
        progress: &(dyn Fn(&str) + Sync),
    ) -> bool {
        self.with_lock(&format!("fetch-{}", cfg.name), || {
            let prev = self.fetch_states();
            let last = prev
                .get(&cfg.name)
                .and_then(|m| m.get(base))
                .cloned()
                .unwrap_or_default();
            if !force
                && last.attempted_at != 0
                && now_secs().saturating_sub(last.attempted_at) < FETCH_MIN_GAP
            {
                return Ok(false);
            }
            progress(&format!("Fetching origin/{base} for {}", cfg.name));
            let res = fetch_base(&cfg.path, base, FETCH_LIMIT);
            let now = now_secs();
            let st = FetchState {
                attempted_at: now,
                fetched_at: if res.is_ok() {
                    Some(now)
                } else {
                    last.fetched_at
                },
                error: res.err(),
            };
            // A short lock of its own: other repos' fetches write the same file.
            self.with_lock("fetchstate", || {
                let mut all = self.fetch_states();
                all.entry(cfg.name.clone())
                    .or_default()
                    .insert(base.to_string(), st);
                let tmp = self.fetch_path().with_extension("tmp");
                fs::write(
                    &tmp,
                    serde_json::to_vec_pretty(&all).map_err(|e| err("IO", e.to_string()))?,
                )?;
                fs::rename(&tmp, self.fetch_path())?;
                Ok(())
            })?;
            Ok(true)
        })
        .unwrap_or(false)
    }

    /// One fetch per distinct (repo, base) the task is measured against, in parallel.
    /// Returns whether any fetch ran.
    pub fn sync_task(
        &self,
        task_id: &str,
        force: bool,
        progress: &(dyn Fn(&str) + Sync),
    ) -> Result<bool> {
        let reg = self.load()?;
        let task = Self::task(&reg, task_id)?;
        let mut pairs: Vec<(&RepoCfg, String)> = vec![];
        for tr in &task.repos {
            let cfg = Self::repo_cfg(&reg, &tr.repo)?;
            let base = Self::task_base(cfg, tr).0;
            if !pairs.iter().any(|(c, b)| c.name == cfg.name && *b == base) {
                pairs.push((cfg, base));
            }
        }
        Ok(std::thread::scope(|s| {
            let hs: Vec<_> = pairs
                .iter()
                .map(|(c, b)| s.spawn(move || self.sync_base(c, b, force, progress)))
                .collect();
            hs.into_iter()
                .fold(false, |any, h| h.join().unwrap_or(false) || any)
        }))
    }

    fn with_fetch_info(&self, mut st: Vec<RepoStatus>) -> Vec<RepoStatus> {
        let all = self.fetch_states();
        for s in &mut st {
            if let Some(f) = all.get(&s.repo).and_then(|m| m.get(&s.base)) {
                s.fetched_at = f.fetched_at;
                s.fetch_error = f.error.clone();
            }
        }
        st
    }

    fn statuses(reg: &Registry, task: &Task) -> Result<Vec<RepoStatus>> {
        std::thread::scope(|s| {
            let hs: Vec<_> = task
                .repos
                .iter()
                .map(|tr| s.spawn(move || Self::repo_status(reg, task, tr)))
                .collect();
            hs.into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(err("PANIC", "status thread panicked")))
                })
                .collect()
        })
    }

    /// Fetches the base first (throttled); see `status_cached` to skip that.
    pub fn status(&self, task_id: &str) -> Result<Vec<RepoStatus>> {
        self.sync_task(task_id, false, &|_| {})?;
        self.status_cached(task_id)
    }

    /// Measured against whatever origin/<base> was last fetched; never touches the network.
    pub fn status_cached(&self, task_id: &str) -> Result<Vec<RepoStatus>> {
        let reg = self.load()?;
        let task = Self::task(&reg, task_id)?;
        Ok(self.with_fetch_info(Self::statuses(&reg, task)?))
    }

    /// Only an untouched repo can leave a task: no commits beyond base, nothing uncommitted.
    pub fn remove_repo(&self, task_id: &str, repo: &str) -> Result<()> {
        self.with_lock("ops", || {
            let reg = self.load()?;
            let task = Self::task(&reg, task_id)?;
            let tr = task
                .repos
                .iter()
                .find(|r| r.repo == repo)
                .ok_or_else(|| err("NO_REPO", format!("{repo} is not in task {task_id}")))?;
            let cfg = Self::repo_cfg(&reg, repo)?;
            let st = Self::repo_status(&reg, task, tr)?;
            if !st.dirty.is_empty() {
                return Err(err(
                    "DIRTY",
                    format!("{repo} has {} uncommitted change(s)", st.dirty.len()),
                ));
            }
            if st.ahead > 0 {
                return Err(err(
                    "HAS_COMMITS",
                    format!("{repo} has {} commit(s) beyond {}", st.ahead, st.base),
                ));
            }
            save_keep(
                &tr.folder,
                &cfg.keep,
                &self.home.join("archive").join(&task.id).join(repo),
            )?;
            Self::remove_worktree(cfg, &tr.folder, false)?;
            if tr.created_branch {
                git(&cfg.path, ["branch", "-D", &task.branch])?;
            }
            self.mutate(|r| {
                Self::task_mut(r, task_id)?.repos.retain(|x| x.repo != repo);
                Ok(())
            })
        })
    }

    /// Ignored files (node_modules, _build, dist) go with the worktree; git refuses only untracked
    /// or modified files, and force is passed only after that work has been saved.
    fn remove_worktree(cfg: &RepoCfg, folder: &Path, force: bool) -> Result<()> {
        for f in links(cfg) {
            let p = folder.join(f);
            match fs::symlink_metadata(&p) {
                Ok(m) if m.file_type().is_symlink() => fs::remove_file(&p)?,
                // A harness may replace the link with its own copy (write + rename). Callers
                // archive `keep` files first, so it's removed here rather than block git.
                Ok(m) if m.is_file() && AGENT_LINKS.contains(&f) => fs::remove_file(&p)?,
                _ => {}
            }
        }
        let mut args: Vec<&std::ffi::OsStr> = vec!["worktree".as_ref(), "remove".as_ref()];
        if force {
            args.push("--force".as_ref());
        }
        args.push(folder.as_os_str());
        git(&cfg.path, args)?;
        Ok(())
    }

    /// One patch per repo. All = committed + uncommitted (incl. untracked) vs the merge-base;
    /// committed = merge-base..HEAD; uncommitted = HEAD vs the working state.
    pub fn patch(
        &self,
        task_id: &str,
        mode: PatchMode,
        only: Option<&str>,
    ) -> Result<Vec<RepoPatch>> {
        self.sync_task(task_id, false, &|_| {})?;
        self.patch_cached(task_id, mode, only)
    }

    /// Like `patch`, but against the last fetched origin/<base>; never touches the network.
    pub fn patch_cached(
        &self,
        task_id: &str,
        mode: PatchMode,
        only: Option<&str>,
    ) -> Result<Vec<RepoPatch>> {
        let reg = self.load()?;
        let task = Self::task(&reg, task_id)?;
        let mut out = vec![];
        for tr in &task.repos {
            if only.is_some_and(|o| o != tr.repo) {
                continue;
            }
            let cfg = Self::repo_cfg(&reg, &tr.repo)?;
            let mb = git(
                &tr.folder,
                ["merge-base", &Self::task_base(cfg, tr).1, "HEAD"],
            )?;
            let tree = if mode == PatchMode::Committed {
                "HEAD".to_string()
            } else {
                snapshot_tree(&tr.folder)?
            };
            let from = if mode == PatchMode::Uncommitted {
                "HEAD".to_string()
            } else {
                mb
            };
            out.push(RepoPatch {
                repo: tr.repo.clone(),
                patch: git_raw(
                    &tr.folder,
                    ["diff", "--binary", "--full-index", &from, &tree],
                )?,
            });
        }
        Ok(out)
    }

    fn check(reg: &Registry, task: &Task) -> Result<(DoneCheck, Vec<RepoStatus>)> {
        let st = Self::statuses(reg, task)?;
        let mut risks = vec![];
        for s in &st {
            let mut why = vec![];
            if !s.dirty.is_empty() {
                why.push(format!("{} uncommitted change(s)", s.dirty.len()));
            }
            if s.unpushed > 0 {
                why.push(format!("{} commit(s) not pushed", s.unpushed));
            }
            if !why.is_empty() {
                risks.push(Risk {
                    repo: s.repo.clone(),
                    why: why.join(", "),
                });
            }
        }
        let leftovers = if task.owned {
            sorted_names(&task.folder)
                .into_iter()
                .filter(|n| !task.repos.iter().any(|r| &r.repo == n))
                .collect()
        } else {
            vec![]
        };
        Ok((
            DoneCheck {
                folder: task.folder.clone(),
                owned: task.owned,
                risks,
                leftovers,
            },
            st,
        ))
    }

    /// Everything `done` would refuse over, without changing anything.
    pub fn done_check(&self, task_id: &str) -> Result<DoneCheck> {
        self.sync_task(task_id, false, &|_| {})?;
        self.done_check_cached(task_id)
    }

    pub fn done_check_cached(&self, task_id: &str) -> Result<DoneCheck> {
        let reg = self.load()?;
        Ok(Self::check(&reg, Self::task(&reg, task_id)?)?.0)
    }

    /// Finish a task. Refuses, changing nothing, while:
    /// - any repo has uncommitted work or unpushed commits, unless `force`. Forced, nothing is
    ///   lost from git: uncommitted work is saved under refs/tasks/<id>/<repo>, and a branch with
    ///   unpushed commits is kept. A branch is deleted only if the tool created it and every
    ///   commit on it is pushed (or merged into base).
    /// - an owned folder holds anything besides its worktrees, unless `leftovers` says to
    ///   archive (move to <home>/archive/<id>/_task) or delete it.
    ///
    /// Files worth keeping inside worktrees (CLAUDE.local.md, …) are always archived first. A
    /// folder task's own folder and files are never touched; only worktrees made in it go.
    pub fn done(&self, task_id: &str, opts: DoneOpts) -> Result<DoneResult> {
        self.done_with(task_id, opts, &|_| {})
    }

    /// `done`, reporting each step. Always fetches the base first, so "pushed or merged" is judged
    /// against what origin has now, and does so before taking the lock so a slow network
    /// doesn't hold up other operations.
    pub fn done_with(
        &self,
        task_id: &str,
        opts: DoneOpts,
        progress: &(dyn Fn(&str) + Sync),
    ) -> Result<DoneResult> {
        self.sync_task(task_id, true, progress)?;
        self.done_after_sync(task_id, opts, progress)
    }

    /// `done` for a caller that has just run `sync_task(.., true, ..)` itself.
    pub fn done_after_sync(
        &self,
        task_id: &str,
        opts: DoneOpts,
        progress: &(dyn Fn(&str) + Sync),
    ) -> Result<DoneResult> {
        self.with_lock("ops", || {
            progress("Checking for unsaved work");
            let reg = self.load()?;
            let task = Self::task(&reg, task_id)?.clone();
            let (chk, st) = Self::check(&reg, &task)?;
            if !chk.risks.is_empty() && !opts.force {
                let lines: Vec<String> = chk.risks.iter().map(|r| format!("{}: {}", r.repo, r.why)).collect();
                return Err(err(
                    "NOT_PUSHED",
                    format!(
                        "not everything is pushed:\n{}\nPush it, or force: unpushed commits stay on the local branch and uncommitted work is saved under refs/tasks/{}/<repo>.",
                        lines.join("\n"),
                        task.id
                    ),
                ));
            }
            if !chk.leftovers.is_empty() && opts.leftovers.is_none() {
                return Err(err(
                    "LEFTOVERS",
                    format!(
                        "the task folder holds {} item(s) outside git: {}\nChoose: archive (moved to {}) or delete.",
                        chk.leftovers.len(),
                        chk.leftovers.join(", "),
                        self.home.join("archive").join(&task.id).join("_task").display()
                    ),
                ));
            }
            let archive_dir = self.home.join("archive").join(&task.id);
            let mut repos = vec![];
            for (tr, s) in task.repos.iter().zip(st.iter()) {
                let cfg = Self::repo_cfg(&reg, &tr.repo)?;
                let mut res =
                    DoneRepo { repo: tr.repo.clone(), branch: "kept", reason: None, safety_ref: None, archived: None };
                if !s.dirty.is_empty() {
                    let tree = snapshot_tree(&tr.folder)?;
                    let c = git(
                        &tr.folder,
                        ["commit-tree", &tree, "-p", "HEAD", "-m", &format!("park: {}", task.title), "-m", &format!("Task-Park: {}", task.id)],
                    )?;
                    let r = format!("refs/tasks/{}/{}", task.id, tr.repo);
                    git(&cfg.path, ["update-ref", &r, &c, ""])?;
                    res.safety_ref = Some(r);
                }
                if !save_keep(&tr.folder, &cfg.keep, &archive_dir.join(&tr.repo))?.is_empty() {
                    res.archived = Some(archive_dir.join(&tr.repo));
                }
                progress(&format!("Removing worktree {}", tr.repo));
                if exists(&tr.folder) {
                    Self::remove_worktree(cfg, &tr.folder, !s.dirty.is_empty())?;
                } else {
                    let _ = git(&cfg.path, ["worktree", "prune"]);
                }
                if !tr.created_branch {
                    res.reason = Some("branch existed before the task".into());
                } else if res.safety_ref.is_some() {
                    res.reason = Some("uncommitted work was saved".into());
                } else if s.unpushed > 0 {
                    res.reason = Some(format!("{} commit(s) not pushed", s.unpushed));
                } else {
                    if ref_exists(&cfg.path, &format!("refs/heads/{}", task.branch)) {
                        git(&cfg.path, ["branch", "-D", &task.branch])?;
                    }
                    res.branch = "deleted";
                }
                repos.push(res);
                self.mutate(|r| {
                    Self::task_mut(r, task_id)?.repos.retain(|x| x.repo != tr.repo);
                    Ok(())
                })?;
            }
            let (mut archived, mut deleted, mut folder_removed) = (None, vec![], false);
            if task.owned && task.folder.exists() {
                let rest = sorted_names(&task.folder);
                match (rest.is_empty(), opts.leftovers) {
                    (true, _) => {}
                    (false, Some(Leftovers::Delete)) => {
                        for n in &rest {
                            remove_tree(&task.folder.join(n))?;
                        }
                        deleted = rest;
                    }
                    // Archive is the default for anything that appeared after the check.
                    (false, _) => {
                        let dest = archive_dir.join("_task");
                        for n in &rest {
                            move_tree(&task.folder.join(n), &dest.join(n))?;
                        }
                        archived = Some(dest);
                    }
                }
                fs::remove_dir(&task.folder)?;
                tidy_ws_tasks(&task.folder);
                folder_removed = true;
            }
            self.finish(&task, "done")?;
            Ok(DoneResult { repos, folder: task.folder.clone(), folder_removed, archived, deleted })
        })
    }

    /// Cancel a task: remove everything it made, without the push checks of `done` (the caller
    /// has confirmed, having seen `done_check`). Worktrees are removed with their changes, the
    /// task branches the tool created are deleted locally, and a scratch folder is deleted with
    /// its contents. Never touched: remote branches, branches that existed before the task, a
    /// folder task's own folder, and a folder chosen with "work in a folder".
    pub fn cancel(&self, task_id: &str) -> Result<CancelResult> {
        self.with_lock("ops", || {
            let reg = self.load()?;
            let task = Self::task(&reg, task_id)?.clone();
            let (mut repos, mut branches_deleted) = (vec![], vec![]);
            for tr in &task.repos {
                let cfg = Self::repo_cfg(&reg, &tr.repo)?;
                if Self::remove_worktree(cfg, &tr.folder, true).is_err() {
                    // The folder was deleted by hand: forget the worktree, then clear what's left.
                    let _ = git(&cfg.path, ["worktree", "prune"]);
                    if exists(&tr.folder) {
                        remove_tree(&tr.folder)?;
                    }
                }
                if tr.created_branch
                    && ref_exists(&cfg.path, &format!("refs/heads/{}", task.branch))
                {
                    git(&cfg.path, ["branch", "-D", &task.branch])?;
                    branches_deleted.push(format!("{}: {}", tr.repo, task.branch));
                }
                repos.push(tr.repo.clone());
                self.mutate(|r| {
                    Self::task_mut(r, task_id)?
                        .repos
                        .retain(|x| x.repo != tr.repo);
                    Ok(())
                })?;
            }
            let mut folder_removed = false;
            if task.owned && exists(&task.folder) {
                remove_tree(&task.folder)?;
                tidy_ws_tasks(&task.folder);
                folder_removed = true;
            }
            self.finish(&task, "cancelled")?;
            Ok(CancelResult {
                repos,
                branches_deleted,
                folder: task.folder.clone(),
                folder_removed,
            })
        })
    }

    /// Whether a git repo exists at `path`; used to tell users why a folder is not a repo.
    pub fn is_repo(path: &Path) -> bool {
        git_ok(path, ["rev-parse", "--git-dir"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_shapes_titles() {
        assert_eq!(slug("Fix login: redirect loop!"), "fix-login-redirect-loop");
        assert_eq!(slug("   "), "task");
        assert_eq!(slug("ÄÖ"), "task");
        assert!(slug(&"a b ".repeat(40)).len() <= 40);
        assert!(!slug(&"ab ".repeat(30)).ends_with('-'));
    }

    #[test]
    fn iso_time_looks_right() {
        let t = now_iso();
        assert_eq!(t.len(), 24, "{t}");
        assert!(t.starts_with("20") && t.ends_with('Z'), "{t}");
    }

    #[test]
    fn uuid_check_is_strict() {
        assert!(is_uuid("0f8fad5b-d9cb-469f-a165-70867728950e"));
        assert!(!is_uuid("0F8FAD5B-D9CB-469F-A165-70867728950E"));
        assert!(!is_uuid("../../etc"));
    }
}
