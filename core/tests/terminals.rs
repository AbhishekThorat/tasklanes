//! Real terminals through the same service the desktop app calls: a shell per tab in the task
//! folder, `tl` on PATH, scrollback, status from the foreground program and the bell, clean
//! shutdown, and `done` closing a task's terminals only once it goes ahead.
mod common;
use common::*;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tl_core::engine::{DoneOpts, Engine, Leftovers, NewTask};
use tl_core::service::Service;
use tl_core::term::TermOpts;

fn service(w: &Ws) -> Service {
    let bin = ts_bin().parent().unwrap().to_path_buf();
    Service::new(
        Engine::new(&w.home),
        TermOpts {
            shell: PathBuf::from("/bin/sh"),
            home: w.home.clone(),
            bin_dir: Some(bin),
        },
    )
}

/// Collects a terminal's output (scrollback, then live).
struct Screen(Arc<Mutex<String>>);

impl Screen {
    fn attach(s: &Service, term: &str) -> Screen {
        let log = Arc::new(Mutex::new(String::new()));
        let l = log.clone();
        s.attach(term, Box::new(move |d| l.lock().unwrap().push_str(d)))
            .unwrap();
        Screen(log)
    }
    fn mark(&self) -> usize {
        self.0.lock().unwrap().len()
    }
    fn wait(&self, from: usize, needle: &str) -> String {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let text = self.0.lock().unwrap()[from..].to_string();
            if text.contains(needle) {
                return text;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {needle:?}; got:\n{text}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Runs a command and returns the output up to an end marker that only its output (never the
/// echoed command line) contains.
fn run(s: &Service, scr: &Screen, term: &str, cmd: &str) -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let m = scr.mark();
    s.terms
        .input(term, &format!("{cmd}; echo \"@@\"\"{k}\"\r"))
        .unwrap();
    let out = scr.wait(m, &format!("@@{k}"));
    // Keep only what follows the echoed command line (the last echo: a shell still starting
    // up gets the raw tty echo first, then echoes the line again).
    let echoed = format!("\"@@\"\"{k}\"");
    let after = out
        .rfind(&echoed)
        .map(|i| &out[i + echoed.len()..])
        .unwrap_or(&out);
    after
        .split_once('\n')
        .map(|(_, rest)| rest.to_string())
        .unwrap_or_else(|| after.to_string())
}

fn wait_state(s: &Service, term: &str, want: &[&str]) -> tl_core::term::TermInfo {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let i = s.terms.info(term).unwrap();
        if want.contains(&i.state) {
            return i;
        }
        assert!(
            Instant::now() < end,
            "state stuck at {} ({}), wanted {want:?}",
            i.state,
            i.label
        );
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn a_terminal_runs_a_shell_in_the_task_folder_with_ts_on_path_for_that_task() {
    let w = make_workspace(true);
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "term".into(),
                repos: vec!["web".into()],
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let term = c.term.unwrap();
    assert_eq!((term.n, term.task_id.as_str()), (1, c.task.id.as_str()));
    let scr = Screen::attach(&s, &term.id);
    let out = run(
        &s,
        &scr,
        &term.id,
        "echo hi-$((40+2)); pwd; echo task=$TL_TASK",
    );
    assert!(out.contains("hi-42"));
    assert!(
        out.lines().any(|l| l.trim() == w.ws.display().to_string()),
        "starts in the workspace root: {out}"
    );
    assert!(out.contains(&format!("task={}", c.task.id)));
    let st = run(&s, &scr, &term.id, "tl status");
    assert!(st.contains("web: task/term-"), "{st}");
    let added = run(&s, &scr, &term.id, "tl add-repo infra && echo ADDED");
    assert!(added.contains("ADDED"), "{added}");
    let st = s.state().unwrap();
    assert_eq!(
        st.tasks[0].repos,
        ["web", "infra"],
        "a CLI change inside the terminal shows in the app"
    );
    s.shutdown();
}

#[test]
fn terminal_here_opens_in_the_repos_worktree_and_resumes_a_parked_task() {
    let w = make_workspace(true);
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "here".into(),
                repos: vec!["web".into()],
                ..Default::default()
            },
            false,
        )
        .unwrap();
    s.park(&c.task.id).unwrap();
    let term = s.open_term_in(&c.task.id, "web").unwrap();
    let scr = Screen::attach(&s, &term.id);
    let out = run(&s, &scr, &term.id, "pwd -P");
    let want = std::fs::canonicalize(w.folder(&c.task, "web")).unwrap();
    assert!(out.contains(want.to_str().unwrap()), "{out}");
    assert!(!s.engine.get_task(&c.task.id).unwrap().parked);
    assert_eq!(code(s.open_term_in(&c.task.id, "api")), "NO_REPO");
    s.shutdown();
}

#[test]
fn a_second_view_gets_the_scrollback_then_live_output_in_order() {
    let w = plain_home();
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "scroll".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let id = c.term.unwrap().id;
    let a = Screen::attach(&s, &id);
    run(&s, &a, &id, "for i in 1 2 3; do echo line-$i; done");
    let b = Screen::attach(&s, &id);
    assert!(
        b.wait(0, "line-3").contains("line-1"),
        "scrollback replayed"
    );
    run(&s, &b, &id, "echo after");
    let text = a.0.lock().unwrap().clone();
    let (p1, p3, pa) = (
        text.find("line-1\r\n").unwrap(),
        text.find("line-3\r\n").unwrap(),
        text.rfind("after").unwrap(),
    );
    assert!(p1 < p3 && p3 < pa, "both views see the same ordered stream");
    s.shutdown();
}

#[test]
fn status_follows_the_foreground_program_and_the_bell() {
    let w = plain_home();
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "status".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let id = c.term.unwrap().id;
    let scr = Screen::attach(&s, &id);
    run(&s, &scr, &id, "echo ready");
    let idle = wait_state(&s, &id, &["idle"]);
    assert_eq!(idle.label, "sh");
    s.terms.input(&id, "sleep 20\r").unwrap();
    let i = wait_state(&s, &id, &["running", "busy"]);
    assert_eq!(i.label, "sleep");
    s.terms.input(&id, "\x03").unwrap();
    wait_state(&s, &id, &["idle"]);
    // A program that prints continuously reads as busy.
    s.terms
        .input(&id, "while true; do echo tick; sleep 0.2; done\r")
        .unwrap();
    let busy = wait_state(&s, &id, &["busy"]);
    assert_eq!(busy.label, "sleep", "the loop's current foreground child");
    s.terms.input(&id, "\x03").unwrap();
    // A bare bell means the program wants attention; an OSC title sequence does not.
    run(&s, &scr, &id, "printf '\\033]0;title\\007'; echo osc-done");
    std::thread::sleep(Duration::from_millis(100));
    assert_ne!(s.terms.info(&id).unwrap().state, "input");
    run(&s, &scr, &id, "printf 'need you\\007\\n'");
    wait_state(&s, &id, &["input"]);
    s.terms.input(&id, "\r").unwrap();
    wait_state(&s, &id, &["idle", "busy"]);
    assert_ne!(
        s.terms.info(&id).unwrap().state,
        "input",
        "typing clears it"
    );
    s.shutdown();
}

#[test]
fn exit_is_reported_and_closing_hangs_up_running_programs() {
    let w = plain_home();
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "close".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let t1 = c.term.unwrap().id;
    let scr = Screen::attach(&s, &t1);
    let m = scr.mark();
    s.terms.input(&t1, "exit\r").unwrap();
    scr.wait(m, "[process exited");
    wait_state(&s, &t1, &["exited"]);
    s.terms.input(&t1, "ignored\r").unwrap();
    let t2 = s.open_term(&c.task.id).unwrap();
    assert_eq!(t2.n, 2, "tab numbers keep counting");
    let scr2 = Screen::attach(&s, &t2.id);
    let out = run(&s, &scr2, &t2.id, "sleep 60 & echo BG=$! ");
    let bg: i32 = out
        .split("BG=")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no BG pid in {out:?}"));
    s.terms.input(&t2.id, "sleep 60\r").unwrap();
    let fg = wait_state(&s, &t2.id, &["running", "busy"]);
    assert!(alive(t2.pid) && alive(bg));
    s.terms.close(&t2.id);
    let end = Instant::now() + Duration::from_secs(5);
    while (alive(t2.pid) || alive(bg)) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!alive(t2.pid), "shell gone");
    assert!(!alive(bg), "background job hung up with its shell");
    assert_eq!(fg.label, "sleep");
    assert_eq!(code(s.terms.info(&t2.id)), "NO_TERM");
    assert_eq!(
        s.state().unwrap().tasks[0].terms.len(),
        1,
        "only the exited tab remains"
    );
    s.shutdown();
}

#[test]
fn done_leaves_terminals_alone_when_refused_and_closes_them_when_it_goes_ahead() {
    let w = make_workspace(true);
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "done".into(),
                repos: vec!["web".into()],
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let id = c.term.unwrap().id;
    let scr = Screen::attach(&s, &id);
    run(
        &s,
        &scr,
        &id,
        &format!(
            "cd {} && echo wip > wip.txt && echo MADE",
            w.folder(&c.task, "web").display()
        ),
    );
    s.terms.input(&id, "sleep 60\r").unwrap();
    let pid = wait_state(&s, &id, &["running", "busy"]).pid;
    assert_eq!(code(s.done(&c.task.id, DoneOpts::default())), "NOT_PUSHED");
    assert!(alive(pid), "a refused done keeps the terminal");
    assert_eq!(s.state().unwrap().tasks[0].terms.len(), 1);
    let chk = s.done_check(&c.task.id).unwrap();
    assert_eq!(chk.risks[0].repo, "web");
    let r = s
        .done(
            &c.task.id,
            DoneOpts {
                force: true,
                leftovers: None,
            },
        )
        .unwrap();
    assert!(r.repos[0].safety_ref.is_some());
    assert!(!alive(pid), "terminals hung up before the folder went");
    assert!(!exists(&c.task.folder));
    assert!(s.state().unwrap().tasks.is_empty());
    assert_eq!(
        git(&w.repo("web"), &["status", "--porcelain"]),
        "",
        "the work went to the worktree, not the main clone"
    );
}

#[test]
fn done_on_a_scratch_task_with_files_from_its_terminal_asks_then_archives() {
    let w = plain_home();
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "notes".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let id = c.term.unwrap().id;
    let scr = Screen::attach(&s, &id);
    run(&s, &scr, &id, "echo 'idea' > ideas.md && echo OK");
    assert_eq!(code(s.done(&c.task.id, DoneOpts::default())), "LEFTOVERS");
    assert_eq!(
        s.terms.info(&id).unwrap().state,
        "idle",
        "still open after the refusal"
    );
    let r = s
        .done(
            &c.task.id,
            DoneOpts {
                force: false,
                leftovers: Some(Leftovers::Archive),
            },
        )
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(r.archived.unwrap().join("ideas.md")).unwrap(),
        "idea\n"
    );
}

#[test]
fn ten_tasks_each_with_a_terminal_run_at_once_without_crosstalk() {
    let w = plain_home();
    let s = service(&w);
    let made: Vec<_> = (0..10)
        .map(|i| {
            s.create_task(
                &NewTask {
                    title: format!("t{i}"),
                    ..Default::default()
                },
                true,
            )
            .unwrap()
        })
        .collect();
    let screens: Vec<Screen> = made
        .iter()
        .map(|c| Screen::attach(&s, &c.term.as_ref().unwrap().id))
        .collect();
    let marks: Vec<usize> = screens.iter().map(|x| x.mark()).collect();
    for (i, c) in made.iter().enumerate() {
        s.terms
            .input(
                &c.term.as_ref().unwrap().id,
                &format!("for n in 1 2 3; do echo out-{i}-$n; sleep 0.1; done; echo END-{i}\r"),
            )
            .unwrap();
    }
    for (i, scr) in screens.iter().enumerate() {
        let text = scr.wait(marks[i], &format!("END-{i}"));
        for j in (0..10).filter(|&j| j != i) {
            assert!(
                !text.contains(&format!("out-{j}-")),
                "terminal {i} shows output of {j}"
            );
        }
    }
    let st = s.state().unwrap();
    assert!(st.tasks.iter().all(|t| t.terms.len() == 1));
    s.shutdown();
    for c in &made {
        let pid = c.term.as_ref().unwrap().pid;
        let end = Instant::now() + Duration::from_secs(3);
        while alive(pid) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(pid), "shutdown closes every shell");
    }
}

#[test]
fn resize_and_unicode_survive_the_round_trip() {
    let w = plain_home();
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "size".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let id = c.term.unwrap().id;
    s.terms.resize(&id, 132, 40).unwrap();
    s.terms.resize(&id, 0, 0).unwrap(); // ignored, not an error
    let scr = Screen::attach(&s, &id);
    let out = run(&s, &scr, &id, "stty size; echo 'héllo ✓ 日本'");
    assert!(out.contains("40 132"), "{out}");
    assert!(out.contains("héllo ✓"));
    s.shutdown();
}

#[test]
fn the_repos_view_reports_dependency_state_per_worktree() {
    let w = make_workspace(true);
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "deps".into(),
                repos: vec!["web".into(), "api".into(), "infra".into()],
                ..Default::default()
            },
            false,
        )
        .unwrap();
    assert!(c.term.is_none());
    let view = |r: &str| {
        s.repos(&c.task.id)
            .unwrap()
            .into_iter()
            .find(|v| v.status.repo == r)
            .unwrap()
    };
    assert_eq!(
        view("web").deps.unwrap(),
        tl_core::deps::DepsInfo {
            cmd: "yarn install",
            state: "none"
        }
    );
    assert_eq!(view("api").deps.unwrap().cmd, "mix deps.get");
    assert!(view("infra").deps.is_none());
    let web = c.task.folder.join("web");
    write(&web.join("node_modules/.yarn-state.yml"), "x");
    assert_eq!(view("web").deps.unwrap().state, "installed");
    std::thread::sleep(Duration::from_millis(1100)); // mtime granularity on some filesystems
    write(&web.join("yarn.lock"), "lock-v2\n");
    assert_eq!(view("web").deps.unwrap().state, "stale");
    assert_eq!(
        view("web").status.dirty.len(),
        1,
        "yarn.lock changed; node_modules ignored"
    );
    let d = s.diff(&c.task.id, "uncommitted", Some("web")).unwrap();
    assert!(d[0].patch.contains("lock-v2"));
    assert_eq!(code(s.diff(&c.task.id, "nope", None)), "BAD_MODE");
}

#[test]
fn cancel_hangs_up_the_tasks_terminals_and_removes_its_worktrees() {
    let w = make_workspace(true);
    let s = service(&w);
    let c = s
        .create_task(
            &NewTask {
                title: "to cancel".into(),
                repos: vec!["web".into()],
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let other = s
        .create_task(
            &NewTask {
                title: "keeps running".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let term = c.term.unwrap();
    let scr = Screen::attach(&s, &term.id);
    // A program running inside the worktree, like a dev server.
    let wt = w.folder(&c.task, "web");
    run(
        &s,
        &scr,
        &term.id,
        &format!("cd {} && (sleep 60 &) ", wt.display()),
    );
    let r = s.cancel(&c.task.id).unwrap();
    assert!(r.folder_removed && !exists(&wt));
    assert!(!alive(term.pid), "the shell was hung up");
    let st = s.state().unwrap();
    assert_eq!(st.tasks.len(), 1);
    assert_eq!(
        st.tasks[0].terms.len(),
        1,
        "the other task's terminal still runs"
    );
    assert!(alive(other.term.unwrap().pid));
    s.shutdown();
}

#[test]
fn a_terminal_opens_in_the_workspace_root_when_the_tasks_folder_is_gone() {
    let w = make_workspace(true);
    let s = service(&w);
    // A folder task whose folder was moved or deleted, and a "work in folder" that's gone too.
    let mine = w.root.join("my-notes");
    fs::create_dir_all(&mine).unwrap();
    let t =
        w.e.new_task(&NewTask {
            title: "notes".into(),
            folder: Some(mine.clone()),
            ..Default::default()
        })
        .unwrap();
    let elsewhere = w.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    w.e.set_task_cwd(&t.id, Some(&elsewhere)).unwrap();
    fs::remove_dir_all(&elsewhere).unwrap();
    fs::remove_dir_all(&mine).unwrap();
    let reg = w.e.load().unwrap();
    let t = w.e.get_task(&t.id).unwrap();
    let ws = fs::canonicalize(&w.ws).unwrap();
    assert_eq!(fs::canonicalize(Engine::start_dir(&reg, &t)).unwrap(), ws);
    let term = s.open_term(&t.id).expect("the terminal still opens");
    let scr = Screen::attach(&s, &term.id);
    assert!(
        run(&s, &scr, &term.id, "pwd -P").contains(ws.to_str().unwrap()),
        "starts in the workspace root"
    );
    // With no workspace and the scratch folder gone too: the home folder, never a failure.
    let p = plain_home();
    let pt =
        p.e.new_task(&NewTask {
            title: "gone".into(),
            ..Default::default()
        })
        .unwrap();
    fs::remove_dir_all(&pt.folder).unwrap();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert_eq!(Engine::start_dir(&p.e.load().unwrap(), &pt), home);
}
