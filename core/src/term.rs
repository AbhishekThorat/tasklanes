//! Terminals: one real login shell per tab, in the task folder, on a pseudo-terminal.
//! Any harness (claude, kiro-cli, codex, …) runs in them like in Terminal.app.
//!
//! Status needs no harness integration: the foreground process of the pty (`claude`, `yarn`,
//! `git`), recent output (busy) and a bare terminal bell (needs input). Output since the last
//! 256 KB is kept in memory only, so a reconnecting view can replay it.
use crate::error::{err, Result};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SCROLLBACK: usize = 256 * 1024;
pub const BUSY_MS: u64 = 1500;
/// Least gap between two working-time checks of one terminal's output.
const WORK_CHECK_MS: u64 = 250;
const EXIT_MSG: &str = "\r\n\x1b[2m[process exited; close this tab or open a new one]\x1b[0m\r\n";

/// Receives output as it arrives. Called with the terminal's output lock held, so it must be
/// quick (queue or send; no blocking on the terminal).
pub type Sink = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TermInfo {
    pub id: String,
    pub task_id: String,
    pub n: u32,
    /// The foreground program (e.g. claude, yarn) or the shell when it is idle.
    pub label: String,
    /// idle | busy | running | input | exited
    pub state: &'static str,
    pub pid: i32,
}

#[derive(Clone, Debug)]
pub struct TermOpts {
    pub shell: PathBuf,
    pub home: PathBuf,
    /// Put first on PATH so `tl` works inside every terminal.
    pub bin_dir: Option<PathBuf>,
}

impl TermOpts {
    /// The user's shell: $SHELL, else their login shell from the user database (apps started
    /// from Finder may have no $SHELL), else /bin/zsh.
    pub fn from_env(home: PathBuf, bin_dir: Option<PathBuf>) -> Self {
        let shell = std::env::var_os("SHELL")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(login_shell)
            .unwrap_or_else(|| "/bin/zsh".into());
        TermOpts {
            shell,
            home,
            bin_dir,
        }
    }
}

fn login_shell() -> Option<PathBuf> {
    // SAFETY: getpwuid returns a pointer into static storage or null; we copy the string at once.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_shell.is_null() {
            return None;
        }
        let s = std::ffi::CStr::from_ptr((*pw).pw_shell)
            .to_string_lossy()
            .into_owned();
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

struct Out {
    buf: String,
    subs: Vec<(u64, Sink)>,
    next_sub: u64,
}

struct Term {
    id: String,
    task_id: String,
    n: u32,
    shell_name: String,
    pid: i32,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    out: Mutex<Out>,
    bell: AtomicBool,
    exited: AtomicBool,
    last_out_ms: AtomicU64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// OSC sequences (window titles etc.) end in BEL too; only a bare BEL means "attention".
pub fn has_bare_bell(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x1b && b.get(i + 1) == Some(&b']') {
            i += 2;
            while i < b.len() && b[i] != 0x07 && !(b[i] == 0x1b && b.get(i + 1) == Some(&b'\\')) {
                i += 1;
            }
            i += if b.get(i) == Some(&0x1b) { 2 } else { 1 };
            continue;
        }
        if b[i] == 0x07 {
            return true;
        }
        i += 1;
    }
    false
}

/// Turns a byte stream into text without splitting a multi-byte character across chunks.
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(s) => {
                    out.push_str(s);
                    self.pending.clear();
                    return out;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    out.push_str(std::str::from_utf8(&self.pending[..valid]).unwrap_or_default());
                    match e.error_len() {
                        Some(bad) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..valid + bad);
                        }
                        None => {
                            self.pending.drain(..valid);
                            return out;
                        }
                    }
                }
            }
        }
    }
}

fn trim_front(buf: &mut String, cap: usize) {
    if buf.len() <= cap {
        return;
    }
    let mut cut = buf.len() - cap;
    while !buf.is_char_boundary(cut) {
        cut += 1;
    }
    buf.drain(..cut);
}

/// Short name of a process (e.g. "claude", "yarn").
pub fn proc_name(pid: i32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut buf = [0u8; 4 * libc::MAXPATHLEN as usize];
        // SAFETY: the buffer is valid for its length; the kernel writes at most that much.
        let n = unsafe {
            libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut libc::c_void, buf.len() as u32)
        };
        if n > 0 {
            let p = String::from_utf8_lossy(&buf[..n as usize]).into_owned();
            return Path::new(&p)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned());
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|s| s.trim().to_string())
    }
}

/// Shells show their name with a leading "-" when started as login shells.
fn base_name(s: &str) -> String {
    s.trim_start_matches('-').to_string()
}

impl Term {
    /// A program other than the shell holds the terminal (cheap: no process lookup).
    fn program_in_front(&self) -> bool {
        let fg = self
            .master
            .lock()
            .ok()
            .and_then(|m| m.process_group_leader());
        matches!(fg, Some(fg) if fg > 0 && fg != self.pid)
    }

    fn info(&self) -> TermInfo {
        let exited = self.exited.load(Ordering::SeqCst);
        let mut label = self.shell_name.clone();
        let mut foreground = false;
        if !exited {
            let fg = self
                .master
                .lock()
                .ok()
                .and_then(|m| m.process_group_leader());
            if let Some(fg) = fg {
                if fg > 0 && fg != self.pid {
                    if let Some(name) = proc_name(fg) {
                        label = base_name(&name);
                        foreground = label != self.shell_name;
                    }
                }
            }
        }
        let recent = now_ms().saturating_sub(self.last_out_ms.load(Ordering::SeqCst)) < BUSY_MS;
        let state = if exited {
            "exited"
        } else if self.bell.load(Ordering::SeqCst) {
            "input"
        } else if foreground && recent {
            "busy"
        } else if foreground {
            "running"
        } else {
            "idle"
        };
        TermInfo {
            id: self.id.clone(),
            task_id: self.task_id.clone(),
            n: self.n,
            label,
            state,
            pid: self.pid,
        }
    }

    fn emit(&self, s: &str) {
        let mut o = self.out.lock().unwrap();
        o.buf.push_str(s);
        trim_front(&mut o.buf, SCROLLBACK);
        for (_, f) in &o.subs {
            f(s);
        }
    }

    fn hangup(&self) {
        if self.exited.load(Ordering::SeqCst) {
            return;
        }
        let fg = self
            .master
            .lock()
            .ok()
            .and_then(|m| m.process_group_leader());
        // Hang up every process group in this terminal's session ourselves: the foreground
        // program, the shell, and background jobs (`yarn dev &`). Shells are meant to pass the
        // hangup on to their jobs, but bash can be killed before it does, leaving jobs running.
        let mut groups = session_groups(self.pid);
        groups.extend(fg.filter(|&g| g > 0));
        groups.push(self.pid);
        groups.sort_unstable();
        groups.dedup();
        // SAFETY: plain signal delivery to process groups in the session this terminal started
        // (the shell is its session leader, so its pid is the session id).
        unsafe {
            for &g in &groups {
                libc::killpg(g, libc::SIGHUP);
                libc::killpg(g, libc::SIGCONT); // stopped jobs only act on SIGHUP once resumed
            }
        }
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
    }
}

/// Process groups of every process still in session `sid`, other than the session leader's.
/// Processes keep their session id after the leader exits, so this also finds orphaned jobs.
fn session_groups(sid: i32) -> Vec<i32> {
    let mut groups = Vec::new();
    for pid in all_pids() {
        if pid <= 0 || pid == sid {
            continue;
        }
        // SAFETY: getsid/getpgid only read process attributes.
        let (s, g) = unsafe { (libc::getsid(pid), libc::getpgid(pid)) };
        if s == sid && g > 0 {
            groups.push(g);
        }
    }
    groups
}

#[cfg(target_os = "macos")]
fn all_pids() -> Vec<i32> {
    // SAFETY: proc_listallpids fills at most `bytes` of the buffer and returns the count.
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if n <= 0 {
            return Vec::new();
        }
        let mut buf = vec![0i32; n as usize + 64];
        let bytes = (buf.len() * std::mem::size_of::<i32>()) as libc::c_int;
        let got = libc::proc_listallpids(buf.as_mut_ptr().cast(), bytes);
        buf.truncate(got.max(0) as usize);
        buf
    }
}

#[cfg(not(target_os = "macos"))]
fn all_pids() -> Vec<i32> {
    std::fs::read_dir("/proc")
        .map(|d| {
            d.flatten()
                .filter_map(|e| e.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Working time per task, not yet saved: the union over the task's terminals of the moments a
/// program (not the bare shell) was printing, each output counting up to `BUSY_MS`.
#[derive(Default)]
struct Work {
    last_ms: u64,
    pending_ms: u64,
}

type WorkMap = Arc<Mutex<HashMap<String, Work>>>;

fn count_work(work: &WorkMap, task_id: &str, now: u64) {
    let mut w = work.lock().unwrap();
    if !w.contains_key(task_id) {
        w.insert(task_id.to_string(), Work::default());
    }
    let e = w.get_mut(task_id).unwrap();
    e.pending_ms += now.saturating_sub(e.last_ms).min(BUSY_MS);
    e.last_ms = now;
}

pub struct Terminals {
    opts: TermOpts,
    terms: Mutex<HashMap<String, Arc<Term>>>,
    work: WorkMap,
}

impl Terminals {
    pub fn new(opts: TermOpts) -> Self {
        Terminals {
            opts,
            terms: Mutex::new(HashMap::new()),
            work: Arc::default(),
        }
    }

    /// Working time counted since the last call, per task; resets the counts.
    pub fn take_work(&self) -> Vec<(String, u64)> {
        let mut w = self.work.lock().unwrap();
        w.iter_mut()
            .filter(|(_, e)| e.pending_ms > 0)
            .map(|(id, e)| (id.clone(), std::mem::take(&mut e.pending_ms)))
            .collect()
    }

    /// Puts back counts `take_work` returned that could not be saved.
    pub fn restore_work(&self, taken: &[(String, u64)]) {
        let mut w = self.work.lock().unwrap();
        for (id, ms) in taken {
            w.entry(id.clone()).or_default().pending_ms += ms;
        }
    }

    /// Working time counted but not yet taken, for one task.
    pub fn pending_work(&self, task_id: &str) -> u64 {
        self.work
            .lock()
            .unwrap()
            .get(task_id)
            .map_or(0, |e| e.pending_ms)
    }

    fn get(&self, id: &str) -> Result<Arc<Term>> {
        self.terms
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| err("NO_TERM", format!("unknown terminal: {id}")))
    }

    /// Starts `$SHELL -l` in `cwd` with TL_TASK / TL_HOME set and `tl` on PATH.
    pub fn open(&self, task_id: &str, cwd: &Path) -> Result<TermInfo> {
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows: 30,
                cols: 100,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| err("PTY", e.to_string()))?;
        let mut cmd = CommandBuilder::new(&self.opts.shell);
        cmd.arg("-l");
        cmd.cwd(cwd);
        for k in [
            "NODE_OPTIONS",
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_COMMON_DIR",
            "GIT_PREFIX",
        ] {
            cmd.env_remove(k);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TL_TASK", task_id);
        cmd.env("TL_HOME", &self.opts.home);
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8"); // apps started from Finder get no locale
        }
        let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
        let path = match &self.opts.bin_dir {
            Some(b) => {
                // A login shell may put another `tl` (e.g. a repo's bin/tl launcher) ahead of
                // ours; TL_BIN tells that launcher which binary this app ships.
                let tl = b.join("tl");
                if tl.is_file() {
                    cmd.env("TL_BIN", &tl);
                }
                format!("{}:{path}", b.display())
            }
            None => path,
        };
        cmd.env("PATH", path);
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| {
            err(
                "PTY",
                format!("cannot start {}: {e}", self.opts.shell.display()),
            )
        })?;
        drop(pair.slave); // so the reader sees EOF when the shell exits
        let pid = child.process_id().map(|p| p as i32).unwrap_or(0);
        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| err("PTY", e.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| err("PTY", e.to_string()))?;
        let killer = child.clone_killer();
        let n = {
            let terms = self.terms.lock().unwrap();
            terms
                .values()
                .filter(|t| t.task_id == task_id)
                .map(|t| t.n)
                .max()
                .unwrap_or(0)
                + 1
        };
        let shell_name = self
            .opts
            .shell
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "sh".into());
        let term = Arc::new(Term {
            id: uuid::Uuid::new_v4().hyphenated().to_string(),
            task_id: task_id.to_string(),
            n,
            shell_name,
            pid,
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            killer: Mutex::new(killer),
            out: Mutex::new(Out {
                buf: String::new(),
                subs: vec![],
                next_sub: 0,
            }),
            bell: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            last_out_ms: AtomicU64::new(0),
        });
        let t = term.clone();
        let work = self.work.clone();
        std::thread::Builder::new()
            .name(format!("pty-read-{n}"))
            .spawn(move || {
                let mut reader = reader;
                let mut dec = Utf8Stream::default();
                let mut chunk = [0u8; 16 * 1024];
                let mut last_check = 0u64;
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(k) => {
                            let s = dec.push(&chunk[..k]);
                            if s.is_empty() {
                                continue;
                            }
                            let now = now_ms();
                            t.last_out_ms.store(now, Ordering::SeqCst);
                            // A busy program prints many chunks a second; checking the
                            // foreground process and counting a few times a second is enough
                            // (the time in between is counted at the next check).
                            if now.saturating_sub(last_check) >= WORK_CHECK_MS {
                                last_check = now;
                                if t.program_in_front() {
                                    count_work(&work, &t.task_id, now);
                                }
                            }
                            if has_bare_bell(&s) {
                                t.bell.store(true, Ordering::SeqCst);
                            }
                            t.emit(&s);
                        }
                    }
                }
            })
            .map_err(|e| err("PTY", e.to_string()))?;
        let t = term.clone();
        std::thread::Builder::new()
            .name(format!("pty-wait-{n}"))
            .spawn(move || {
                let _ = child.wait();
                // Let the reader drain the last output before the exit note.
                std::thread::sleep(Duration::from_millis(50));
                t.exited.store(true, Ordering::SeqCst);
                t.emit(EXIT_MSG);
            })
            .map_err(|e| err("PTY", e.to_string()))?;
        let info = term.info();
        self.terms.lock().unwrap().insert(term.id.clone(), term);
        Ok(info)
    }

    pub fn info(&self, id: &str) -> Result<TermInfo> {
        Ok(self.get(id)?.info())
    }

    /// A task's terminals, in tab order.
    pub fn list(&self, task_id: &str) -> Vec<TermInfo> {
        let ts: Vec<Arc<Term>> = self
            .terms
            .lock()
            .unwrap()
            .values()
            .filter(|t| t.task_id == task_id)
            .cloned()
            .collect();
        let mut v: Vec<TermInfo> = ts.iter().map(|t| t.info()).collect();
        v.sort_by_key(|t| t.n);
        v
    }

    /// Sends the scrollback to `sink`, then everything after it, in order: both happen under the
    /// output lock, so no live output can slip in between. Returns the subscription id.
    pub fn attach(&self, id: &str, sink: Sink) -> Result<u64> {
        let t = self.get(id)?;
        let mut o = t.out.lock().unwrap();
        if !o.buf.is_empty() {
            sink(&o.buf);
        }
        let sub = o.next_sub;
        o.next_sub += 1;
        o.subs.push((sub, sink));
        Ok(sub)
    }

    pub fn detach(&self, id: &str, sub: u64) {
        if let Ok(t) = self.get(id) {
            t.out.lock().unwrap().subs.retain(|(s, _)| *s != sub);
        }
    }

    pub fn scrollback(&self, id: &str) -> Result<String> {
        Ok(self.get(id)?.out.lock().unwrap().buf.clone())
    }

    pub fn input(&self, id: &str, data: &str) -> Result<()> {
        let t = self.get(id)?;
        if t.exited.load(Ordering::SeqCst) {
            return Ok(());
        }
        t.bell.store(false, Ordering::SeqCst);
        let mut w = t.writer.lock().unwrap();
        w.write_all(data.as_bytes())?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        let t = self.get(id)?;
        if t.exited.load(Ordering::SeqCst)
            || !(2..1000).contains(&cols)
            || !(2..1000).contains(&rows)
        {
            return Ok(());
        }
        let r = t.master.lock().unwrap().resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        r.map_err(|e| err("PTY", e.to_string()))
    }

    /// Hangs up the terminal's programs and forgets it.
    pub fn close(&self, id: &str) {
        let t = self.terms.lock().unwrap().remove(id);
        if let Some(t) = t {
            t.out.lock().unwrap().subs.clear();
            t.hangup();
        }
    }

    pub fn close_task(&self, task_id: &str) -> usize {
        let ids: Vec<String> = self.list(task_id).into_iter().map(|t| t.id).collect();
        for id in &ids {
            self.close(id);
        }
        ids.len()
    }

    pub fn close_all(&self) {
        let ids: Vec<String> = self.terms.lock().unwrap().keys().cloned().collect();
        for id in ids {
            self.close(&id);
        }
    }
}

impl Drop for Terminals {
    fn drop(&mut self) {
        self.close_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bell_ignores_osc_titles() {
        assert!(has_bare_bell("waiting\x07"));
        assert!(!has_bare_bell("\x1b]0;my title\x07prompt$ "));
        assert!(!has_bare_bell("\x1b]2;title\x1b\\ok"));
        assert!(has_bare_bell("\x1b]0;t\x07 then \x07"));
    }

    #[test]
    fn utf8_split_across_chunks() {
        let mut d = Utf8Stream::default();
        let bytes = "héllo ✓".as_bytes();
        let mut out = String::new();
        for b in bytes {
            out.push_str(&d.push(std::slice::from_ref(b)));
        }
        assert_eq!(out, "héllo ✓");
        assert_eq!(d.push(&[0xff, b'a']), "\u{FFFD}a");
    }

    #[test]
    fn scrollback_trims_on_char_boundary() {
        let mut s = "é".repeat(10);
        trim_front(&mut s, 5);
        assert!(s.len() <= 6 && s.chars().all(|c| c == 'é'));
    }
}
