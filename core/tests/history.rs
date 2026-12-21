//! The history of finished tasks: Done and Cancel each add one line to `<home>/history.jsonl`
//! (title, description, summary, outcome, repos, time open and working). A refused Done adds
//! nothing; the file lives in the home, so it outlives the workspace's `.tasks` folder.
mod common;
use common::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tl_core::engine::{iso_at, now_ms, DoneOpts, Engine, Leftovers, NewTask};
use tl_core::service::Service;
use tl_core::term::TermOpts;

fn delete_leftovers() -> DoneOpts {
    DoneOpts {
        force: false,
        leftovers: Some(Leftovers::Delete),
    }
}

#[test]
fn done_and_cancel_are_recorded_newest_first() {
    let w = make_workspace(true);
    let a =
        w.e.new_task(&NewTask {
            title: "Fix login".into(),
            description: Some("redirect loop on Safari".into()),
            repos: vec!["web".into()],
            ..Default::default()
        })
        .unwrap();
    // Made two hours ago, parked for one of them: one hour open.
    let mut reg = w.e.load().unwrap();
    reg.tasks[0].created_at = iso_at(now_ms() - 2 * 3_600_000);
    reg.tasks[0].parked_ms = 3_600_000;
    std::fs::write(w.e.reg_path(), serde_json::to_vec(&reg).unwrap()).unwrap();
    w.e.set_summary(&a.id, Some("Fixed the cookie path.\nDone: all."))
        .unwrap();
    w.e.add_work(&[(a.id.clone(), 90_000)]).unwrap();
    w.e.done(&a.id, delete_leftovers()).unwrap();

    let b = w.new_task("Try a spike", &["api"]);
    w.e.cancel(&b.id).unwrap();

    // The workspace's .tasks went with its last task; the history didn't.
    assert!(!exists(&w.ws.join(".tasks")));
    let h = w.e.history().unwrap();
    assert_eq!(h.len(), 2, "{h:?}");
    let (cancelled, done) = (&h[0], &h[1]);
    assert_eq!(
        (cancelled.title.as_str(), cancelled.outcome.as_str()),
        ("Try a spike", "cancelled")
    );
    assert_eq!(cancelled.repos, ["api"]);
    assert_eq!(done.id, a.id);
    assert_eq!(done.outcome, "done");
    assert_eq!(done.description.as_deref(), Some("redirect loop on Safari"));
    assert_eq!(
        done.summary.as_deref(),
        Some("Fixed the cookie path.\nDone: all.")
    );
    assert_eq!(done.repos, ["web"]);
    assert_eq!(done.branch, a.branch);
    assert_eq!(done.work_ms, 90_000);
    assert!(done.open_ms.abs_diff(3_600_000) < 5000, "{}", done.open_ms);
    assert!(done.ended_at >= done.created_at);
    // Private to the user, like the registry.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(w.e.history_path())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_refused_done_records_nothing() {
    let w = make_workspace(true);
    let t = w.new_task("unsaved", &["web"]);
    write(&w.folder(&t, "web").join("new.txt"), "work\n");
    assert_eq!(code(w.e.done(&t.id, delete_leftovers())), "NOT_PUSHED");
    assert!(w.e.history().unwrap().is_empty());
    assert!(!exists(&w.e.history_path()));
}

#[test]
fn bad_lines_are_skipped_and_clear_forgets_all() {
    let w = plain_home();
    let t =
        w.e.new_task(&NewTask {
            title: "one".into(),
            ..Default::default()
        })
        .unwrap();
    w.e.done(&t.id, delete_leftovers()).unwrap();
    let mut raw = std::fs::read_to_string(w.e.history_path()).unwrap();
    raw.push_str("not json\n{\"cut off\n");
    std::fs::write(w.e.history_path(), raw).unwrap();
    let h = w.e.history().unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].title, "one");
    w.e.clear_history().unwrap();
    w.e.clear_history().unwrap(); // nothing there: fine
    assert!(w.e.history().unwrap().is_empty());
}

#[test]
fn cli_history_lists_limits_and_clears_only_with_yes() {
    let w = plain_home();
    for title in ["first", "second", "third"] {
        let t =
            w.e.new_task(&NewTask {
                title: title.into(),
                ..Default::default()
            })
            .unwrap();
        w.e.cancel(&t.id).unwrap();
    }
    let dir = w.root.clone();
    let v = ok_json(&w.cli(&dir, &["history"]));
    let titles: Vec<&str> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["third", "second", "first"]);
    assert_eq!(v[0]["outcome"], "cancelled");
    assert!(v[0]["openMs"].is_u64() && v[0]["workMs"].is_u64());
    let v = ok_json(&w.cli(&dir, &["history", "--limit", "1"]));
    assert_eq!(v.as_array().unwrap().len(), 1);

    let human = std::process::Command::new(ts_bin())
        .args(["history"])
        .current_dir(&dir)
        .env("TL_HOME", &w.home)
        .output()
        .unwrap();
    let human = String::from_utf8_lossy(&human.stdout);
    assert!(human.contains("cancelled  third"), "{human}");
    assert!(human.contains(" open · 0s working"), "{human}");

    let o = w.cli(&dir, &["history", "--clear"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(w.e.history().unwrap().len(), 3);
    ok_json(&w.cli(&dir, &["history", "--clear", "--yes"]));
    let v = ok_json(&w.cli(&dir, &["history"]));
    assert_eq!(v.as_array().unwrap().len(), 0);
}

#[test]
fn the_app_saves_the_last_working_time_before_recording() {
    let w = plain_home();
    let bin = ts_bin().parent().unwrap().to_path_buf();
    let s = Service::new(
        Engine::new(&w.home),
        TermOpts {
            shell: PathBuf::from("/bin/sh"),
            home: w.home.clone(),
            bin_dir: Some(bin),
        },
    );
    let c = s
        .create_task(
            &NewTask {
                title: "work then done".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let (id, term) = (c.task.id.clone(), c.term.unwrap().id);
    std::thread::sleep(Duration::from_millis(500));
    s.terms
        .input(
            &term,
            "perl -e '$|=1; for (1..8) { print \"tick\\n\"; select(undef,undef,undef,0.2) }'\r",
        )
        .unwrap();
    let end = Instant::now() + Duration::from_secs(15);
    while s.terms.pending_work(&id) < 1000 {
        assert!(Instant::now() < end, "never counted");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Not flushed yet: Done must save it before the task goes.
    assert_eq!(s.engine.get_task(&id).unwrap().work_ms, 0);
    s.done(&id, delete_leftovers()).unwrap();
    let h = s.history().unwrap();
    assert_eq!(h.len(), 1);
    assert!(h[0].work_ms >= 1000, "{}", h[0].work_ms);
    s.shutdown();
}
