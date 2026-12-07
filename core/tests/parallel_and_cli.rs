//! Many tasks at once: threads in one process, separate `tl` processes, a crashed lock holder.
//! And the CLI itself: every command, JSON output, exit codes, finding the task from $TL_TASK.
mod common;
use common::*;
use std::fs;
use std::process::Command;
use std::time::{Duration, Instant};
use tl_core::engine::{DoneOpts, Engine, NewTask};

#[test]
fn ten_tasks_created_and_worked_in_parallel_stay_isolated() {
    let w = make_workspace(true);
    let tasks: Vec<tl_core::Task> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..10)
            .map(|i| {
                let w = &w;
                s.spawn(move || {
                    let repos: Vec<String> = match i % 3 {
                        0 => vec!["web".into(), "api".into()],
                        1 => vec!["api".into()],
                        _ => vec![],
                    };
                    let mut t =
                        w.e.new_task(&NewTask {
                            title: format!("task {i}"),
                            repos,
                            ..Default::default()
                        })
                        .unwrap();
                    if i % 3 == 2 {
                        w.e.add_repo(&t.id, "infra").unwrap();
                        t = w.e.get_task(&t.id).unwrap();
                    }
                    for tr in &t.repos {
                        for round in 0..3 {
                            write(
                                &tr.folder.join(format!("work/t{i}-{round}.txt")),
                                format!("{i}/{round}"),
                            );
                            commit_all(&tr.folder, &format!("t{i} r{round}"));
                        }
                    }
                    t
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let reg = w.e.load().unwrap();
    assert_eq!(reg.tasks.len(), 10, "no registry write was lost");
    for (i, t) in tasks.iter().enumerate() {
        let stored = reg.tasks.iter().find(|x| x.id == t.id).unwrap();
        assert_eq!(stored.repos.len(), t.repos.len(), "task {i}");
        for tr in &t.repos {
            let repo = w.repo(&tr.repo);
            assert_eq!(
                git(
                    &repo,
                    &["rev-list", "--count", &format!("main..{}", t.branch)]
                ),
                "3"
            );
            for f in git(&repo, &["ls-tree", "-r", "--name-only", &t.branch, "work"]).lines() {
                assert!(
                    f.starts_with(&format!("work/t{i}-")),
                    "task {i} has a foreign file {f}"
                );
            }
        }
    }
    for r in ["web", "api", "infra"] {
        assert_eq!(
            git(&w.repo(r), &["status", "--porcelain"]),
            "",
            "workspace {r} untouched"
        );
        assert_eq!(git(&w.repo(r), &["branch", "--show-current"]), "main");
    }
}

#[test]
fn separate_processes_create_add_and_finish_tasks_at_once_without_losing_anything() {
    let w = make_workspace(true);
    let spawn = |args: Vec<String>| {
        Command::new(ts_bin())
            .args(&args)
            .arg("--json")
            .current_dir(&w.root)
            .env("TL_HOME", &w.home)
            .env_remove("TL_TASK")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let kids: Vec<_> = (0..8)
        .map(|i| {
            let mut a = vec!["new".to_string(), format!("proc {i}")];
            if i % 2 == 0 {
                a.extend(["--repo".into(), "web".into()]);
            }
            spawn(a)
        })
        .collect();
    let ids: Vec<String> = kids
        .into_iter()
        .map(|k| {
            ok_json(&k.wait_with_output().unwrap())["id"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(w.e.load().unwrap().tasks.len(), 8);
    // Two processes add the same repo to the same task: one worktree results.
    let both: Vec<_> = (0..2)
        .map(|_| spawn(vec!["add-repo".into(), ids[1].clone(), "infra".into()]))
        .collect();
    let outs: Vec<_> = both
        .into_iter()
        .map(|k| k.wait_with_output().unwrap())
        .collect();
    assert!(outs.iter().any(|o| o.status.success()));
    let t1 = w.e.get_task(&ids[1]).unwrap();
    assert_eq!(t1.repos.len(), 1);
    assert_eq!(worktrees(&w.repo("infra")).len(), 1);
    // Four finish at once (all clean).
    let done: Vec<_> = ids[4..8]
        .iter()
        .map(|id| spawn(vec!["done".into(), id.clone()]))
        .collect();
    for k in done {
        ok_json(&k.wait_with_output().unwrap());
    }
    let left: Vec<String> =
        w.e.load()
            .unwrap()
            .tasks
            .into_iter()
            .map(|t| t.id)
            .collect();
    assert_eq!(left.len(), 4);
    assert!(ids[..4].iter().all(|id| left.contains(id)));
    assert_eq!(
        worktrees(&w.repo("web")).len(),
        2,
        "tasks 0 and 2 keep theirs"
    );
}

#[test]
fn a_lock_left_by_a_killed_process_is_stolen_promptly() {
    let w = plain_home();
    fs::create_dir_all(&w.home).unwrap();
    let mut holder = Command::new("sleep").arg("30").spawn().unwrap();
    let lock = w.home.join("registry.lock");
    fs::create_dir(&lock).unwrap();
    fs::write(lock.join("pid"), holder.id().to_string()).unwrap();
    holder.kill().unwrap();
    holder.wait().unwrap();
    let t0 = Instant::now();
    w.e.new_task(&NewTask {
        title: "after crash".into(),
        ..Default::default()
    })
    .unwrap();
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "took {:?}",
        t0.elapsed()
    );
    assert!(!exists(&lock), "lock released");
    let leftovers: Vec<_> = fs::read_dir(&w.home)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name())
        .collect();
    assert!(
        leftovers
            .iter()
            .all(|n| !n.to_string_lossy().contains(".lock.")),
        "{leftovers:?}"
    );
}

#[test]
fn a_lock_held_by_a_live_process_is_waited_for_not_stolen() {
    let w = plain_home();
    fs::create_dir_all(&w.home).unwrap();
    let mut holder = Command::new("sleep").arg("30").spawn().unwrap();
    let lock = w.home.join("registry.lock");
    fs::create_dir(&lock).unwrap();
    fs::write(lock.join("pid"), holder.id().to_string()).unwrap();
    let home = w.home.clone();
    let h = std::thread::spawn(move || {
        Engine::new(home).new_task(&NewTask {
            title: "waits".into(),
            ..Default::default()
        })
    });
    std::thread::sleep(Duration::from_millis(600));
    assert!(!h.is_finished(), "must wait while the holder lives");
    assert!(w.e.load().unwrap().tasks.is_empty());
    // The holder lets go the way the engine does: move the lock away atomically, then delete
    // it. Deleting in place lets the waiter take the emptied folder mid-delete.
    let gone = w.home.join("registry.lock.released");
    fs::rename(&lock, &gone).unwrap();
    fs::remove_dir_all(&gone).unwrap();
    h.join().unwrap().unwrap();
    holder.kill().unwrap();
    let _ = holder.wait();
}

#[test]
fn inherited_git_dir_and_index_do_not_redirect_the_engine() {
    let w = make_workspace(true);
    let t = w.new_task("env", &["web"]);
    write(&t.folder.join("web/wip.txt"), "x");
    let out = Command::new(ts_bin())
        .args(["status", &t.id, "--json"])
        .env("TL_HOME", &w.home)
        .env("GIT_DIR", w.repo("api").join(".git"))
        .env("GIT_INDEX_FILE", w.root.join("bogus-index"))
        .env("GIT_WORK_TREE", w.repo("api"))
        .output()
        .unwrap();
    let v = ok_json(&out);
    assert_eq!(v[0]["repo"], "web");
    assert_eq!(v[0]["dirty"].as_array().unwrap().len(), 1);
    assert!(!exists(&w.root.join("bogus-index")));
}

#[test]
fn cli_covers_the_whole_flow_with_json_and_exit_codes() {
    let w = make_workspace(true);
    let t = ok_json(&w.cli(&w.root, &["new", "CLI", "flow", "--repo", "web"]));
    let id = t["id"].as_str().unwrap().to_string();
    assert_eq!(t["title"], "CLI flow");
    let folder = std::path::PathBuf::from(t["folder"].as_str().unwrap());
    // Inside the task folder the task needs no id.
    let added = ok_json(&w.cli(&folder, &["add-repo", "api"]));
    assert_eq!(added["repo"], "api");
    assert_eq!(
        ok_json(&w.cli(&folder.join("web"), &["status"]))
            .as_array()
            .unwrap()
            .len(),
        2
    );
    ok_json(&w.cli(&folder, &["remove-repo", "api"]));
    write(&folder.join("web/new.txt"), "n\n");
    let p = ok_json(&w.cli(&folder, &["patch", "--mode", "uncommitted"]));
    assert!(p[0]["patch"].as_str().unwrap().contains("new.txt"));
    let c = ok_json(&w.cli(&folder, &["check"]));
    assert_eq!(c["risks"][0]["repo"], "web");
    let refused = w.cli(&folder, &["done"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("NOT_PUSHED"));
    let list = ok_json(&w.cli(&w.root, &["list"]));
    assert_eq!(list.as_array().unwrap().len(), 1);
    let r = ok_json(&w.cli(&w.root, &["done", &id[..8], "--force"]));
    assert_eq!(r["repos"][0]["branch"], "kept");
    assert_eq!(r["folderRemoved"], true);
    // Plain + folder tasks via the CLI.
    let mine = w.root.join("mine");
    fs::create_dir_all(&mine).unwrap();
    let ft = ok_json(&w.cli(
        &w.root,
        &["new", "mine", "--folder", mine.to_str().unwrap()],
    ));
    assert_eq!(ft["owned"], false);
    let st = ok_json(&w.cli(&w.root, &["new", "scratch"]));
    write(
        &std::path::PathBuf::from(st["folder"].as_str().unwrap()).join("a.txt"),
        "a",
    );
    let r = w.cli(&w.root, &["done", st["id"].as_str().unwrap()]);
    assert!(String::from_utf8_lossy(&r.stderr).contains("LEFTOVERS"));
    let both = w.cli(
        &w.root,
        &["done", st["id"].as_str().unwrap(), "--archive", "--delete"],
    );
    assert!(String::from_utf8_lossy(&both.stderr).contains("USAGE"));
    let d = ok_json(&w.cli(&w.root, &["done", st["id"].as_str().unwrap(), "--delete"]));
    assert_eq!(d["deleted"][0], "a.txt");
    let d = ok_json(&w.cli(&w.root, &["done", ft["id"].as_str().unwrap()]));
    assert_eq!(d["folderRemoved"], false);
    assert!(mine.is_dir());
    let bad = w.cli(&w.root, &["frobnicate"]);
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn cli_uses_ts_task_from_the_terminal_when_cwd_is_outside_any_task() {
    let w = make_workspace(true);
    let t = w.new_task("env task", &["web"]);
    let out = Command::new(ts_bin())
        .args(["status", "--json"])
        .current_dir(&w.root)
        .env("TL_HOME", &w.home)
        .env("TL_TASK", &t.id)
        .output()
        .unwrap();
    assert_eq!(ok_json(&out)[0]["repo"], "web");
    // But cd into another task's folder and that task wins.
    let other = w.new_task("other", &["api"]);
    let out = Command::new(ts_bin())
        .args(["status", "--json"])
        .current_dir(&other.folder)
        .env("TL_HOME", &w.home)
        .env("TL_TASK", &t.id)
        .output()
        .unwrap();
    assert_eq!(ok_json(&out)[0]["repo"], "api");
    let _ = w.e.done(&t.id, DoneOpts::default());
}

#[test]
fn the_pre_rename_home_is_used_in_place_until_a_new_one_exists() {
    let w = plain_home();
    let fake_home = w.root.join("user");
    let old = Engine::new(fake_home.join(".task-switcher"));
    old.new_task(&NewTask {
        title: "from before".into(),
        ..Default::default()
    })
    .unwrap();
    let list = |label: &str| {
        let o = Command::new(ts_bin())
            .args(["list", "--json"])
            .env("HOME", &fake_home)
            .env_remove("TL_HOME")
            .env_remove("TL_TASK")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    assert!(
        list("old home").contains("from before"),
        "old registry read in place"
    );
    assert!(
        !fake_home.join(".tasklanes").exists(),
        "nothing moved or created"
    );
    fs::create_dir_all(fake_home.join(".tasklanes")).unwrap();
    assert!(
        !list("new home").contains("from before"),
        "a new home wins once it exists"
    );
}
