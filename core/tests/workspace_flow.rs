//! The workspace-first flow: a task is a title (and a description); its terminals start in the
//! workspace root; the harness adds worktrees with `tl add-repo` as the work becomes clear; the
//! user can point a task at a folder of theirs; Cancel removes everything a task made; the app
//! warns when a main clone gets edited; skills are listed for dragging into terminals.
mod common;
use common::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tl_core::engine::{Engine, InitOpts, NewTask, PatchMode};
use tl_core::service::Service;
use tl_core::skills;
use tl_core::term::TermOpts;

fn with_desc(w: &Ws, title: &str, desc: &str) -> tl_core::Task {
    w.e.new_task(&NewTask {
        title: title.into(),
        description: Some(desc.into()),
        ..Default::default()
    })
    .unwrap()
}

/// `tl` as a harness runs it inside a task's terminal: from some folder, with $TL_TASK set.
fn ts_in_task(w: &Ws, task: &str, cwd: &Path, args: &[&str]) -> Output {
    Command::new(ts_bin())
        .args(args)
        .current_dir(cwd)
        .env("TL_HOME", &w.home)
        .env("TL_TASK", task)
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    assert!(
        o.status.success(),
        "tl failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim_end().to_string()
}

#[test]
fn a_task_is_a_title_and_a_description_and_starts_in_the_workspace_root() {
    let w = make_workspace(true);
    let t = with_desc(
        &w,
        "Speed up search",
        "  Profile the search endpoint.\nThen fix the slow query.  ",
    );
    assert_eq!(
        t.description.as_deref(),
        Some("Profile the search endpoint.\nThen fix the slow query."),
        "trimmed"
    );
    assert!(t.repos.is_empty() && t.cwd.is_none());
    let reg = w.e.load().unwrap();
    assert_eq!(
        Engine::start_dir(&reg, &t),
        w.ws,
        "terminals start in the workspace root"
    );
    assert!(t.folder.is_dir() && t.folder.starts_with(w.ws.join(".tasks")));
    let blank = with_desc(&w, "No description", "   ");
    assert_eq!(blank.description, None);
    // Without a workspace, a task starts in its own scratch folder.
    let p = plain_home();
    let pt =
        p.e.new_task(&NewTask {
            title: "notes".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(Engine::start_dir(&p.e.load().unwrap(), &pt), pt.folder);
}

#[test]
fn the_harness_adds_worktrees_from_the_workspace_root_and_ts_info_explains_the_task() {
    let w = make_workspace(true);
    let t = with_desc(&w, "Fix checkout", "Totals are wrong for discounts");
    let info = text(&ts_in_task(&w, &t.id, &w.ws, &["info"]));
    for want in [
        "Fix checkout",
        "Totals are wrong for discounts",
        &t.branch,
        &format!("start in {}", w.ws.display()),
        "repos       none yet",
        "can add     api, infra, web",
    ] {
        assert!(info.contains(want), "missing {want:?} in:\n{info}");
    }
    // The harness explored the workspace and decided: web. From the workspace root, by $TL_TASK.
    let path = text(&ts_in_task(&w, &t.id, &w.ws, &["add-repo", "web"]));
    let wt = t.folder.join("web");
    assert_eq!(
        PathBuf::from(&path),
        wt,
        "add-repo prints the worktree path to cd into"
    );
    assert!(
        wt.starts_with(&w.ws),
        "inside the workspace, so a harness started there may edit it"
    );
    assert_eq!(
        text(&ts_in_task(&w, &t.id, &w.repo("api"), &["add-repo", "web"])),
        path,
        "again: the same path"
    );
    assert_eq!(git(&wt, &["branch", "--show-current"]), t.branch);
    write(&wt.join("checkout.js"), "export const total = 1;\n");
    assert_eq!(
        git(&w.repo("web"), &["status", "--porcelain"]),
        "",
        "the main clone is untouched"
    );
    let info = text(&ts_in_task(&w, &t.id, &w.ws, &["info"]));
    assert!(
        info.contains(&format!("repo        web  {}", wt.display()))
            && info.contains("can add     api, infra"),
        "{info}"
    );
    // `tl status` works from inside the worktree too (the task is found by folder).
    let st = text(&ts_in_task(&w, "", &wt, &["status"]));
    assert!(st.contains("web: ") && st.contains("1 uncommitted"), "{st}");
    // Git in the workspace root ignores .tasks if the root is a repo itself.
    git(&w.ws, &["init", "-q"]);
    let root_status = git(&w.ws, &["status", "--porcelain", "--untracked-files=all"]);
    assert!(!root_status.contains(".tasks"), "{root_status}");
}

#[test]
fn work_in_a_folder_moves_where_terminals_start_and_that_folder_is_never_deleted() {
    let w = make_workspace(true);
    let t = w.new_task("docs pass", &[]);
    let mine = w.root.join("my-notes");
    fs::create_dir_all(&mine).unwrap();
    write(&mine.join("draft.md"), "draft\n");
    let t2 = w.e.set_task_cwd(&t.id, Some(&mine)).unwrap();
    assert_eq!(
        Engine::start_dir(&w.e.load().unwrap(), &t2),
        fs::canonicalize(&mine).unwrap()
    );
    assert_eq!(
        code(w.e.set_task_cwd(&t.id, Some(&w.root.join("missing")))),
        "NO_FOLDER"
    );
    assert_eq!(
        code(w.e.set_task_cwd(&t.id, Some(&mine.join("draft.md")))),
        "NO_FOLDER"
    );
    // CLI: reset goes back to the workspace root.
    let out = text(&ts_in_task(&w, &t.id, &w.ws, &["cwd", "--reset"]));
    assert!(out.ends_with(&w.ws.display().to_string()), "{out}");
    w.e.set_task_cwd(&t.id, Some(&mine)).unwrap();
    // A chosen folder that later disappears falls back to the default.
    let gone = w.root.join("gone");
    fs::create_dir_all(&gone).unwrap();
    let t3 = w.e.set_task_cwd(&t.id, Some(&gone)).unwrap();
    fs::remove_dir(&gone).unwrap();
    assert_eq!(Engine::start_dir(&w.e.load().unwrap(), &t3), w.ws);
    w.e.set_task_cwd(&t.id, Some(&mine)).unwrap();
    w.e.cancel(&t.id).unwrap();
    assert_eq!(
        fs::read_to_string(mine.join("draft.md")).unwrap(),
        "draft\n",
        "cancel never touches a chosen folder"
    );
}

#[test]
fn cancel_removes_worktrees_branches_and_the_task_folder_whatever_their_state() {
    let w = make_workspace(true);
    let t = w.new_task("abandon me", &["web", "api", "infra"]);
    let keep = w.new_task("other task", &["web"]);
    // web: committed and pushed; api: committed, not pushed; infra: uncommitted. Plus notes.
    let web = w.folder(&t, "web");
    write(&web.join("a.txt"), "a\n");
    commit_all(&web, "pushed");
    git(&web, &["push", "-q", "-u", "origin", "HEAD"]);
    let api = w.folder(&t, "api");
    write(&api.join("b.ex"), "b\n");
    commit_all(&api, "local only");
    write(
        &w.folder(&t, "infra").join("k8s/deploy.yaml"),
        "kind: Changed\n",
    );
    write(&t.folder.join("notes.md"), "scratch\n");
    write(&web.join("node_modules/x/index.js"), "dep\n");
    let chk = w.e.done_check(&t.id).unwrap();
    assert_eq!(chk.risks.len(), 2, "what the confirm dialog shows: {chk:?}");
    assert_eq!(chk.leftovers, ["notes.md"]);

    let r = w.e.cancel(&t.id).unwrap();
    assert_eq!(r.repos, ["web", "api", "infra"]);
    assert_eq!(r.branches_deleted.len(), 3);
    assert!(r.folder_removed && !exists(&t.folder));
    for repo in ["web", "api", "infra"] {
        assert_eq!(
            git(&w.repo(repo), &["branch", "--list", &t.branch]),
            "",
            "{repo}: local branch deleted"
        );
        assert!(
            !worktrees(&w.repo(repo))
                .iter()
                .any(|p| p.contains("abandon-me")),
            "{repo}: worktree gone"
        );
        assert_eq!(
            git(&w.repo(repo), &["status", "--porcelain"]),
            "",
            "{repo}: main clone untouched"
        );
        assert!(
            git(&w.repo(repo), &["for-each-ref", "refs/tasks"]).is_empty(),
            "{repo}: no safety refs left"
        );
    }
    assert_ne!(
        git(&w.origin("web"), &["branch", "--list", &t.branch]),
        "",
        "the remote branch is never touched"
    );
    assert!(w.e.get_task(&t.id).is_err());
    // The other task is intact, and .tasks stays while it exists.
    assert!(w.folder(&keep, "web").join("README.md").exists());
    assert_eq!(w.e.load().unwrap().tasks.len(), 1);
    w.e.cancel(&keep.id).unwrap();
    assert!(
        !exists(&w.ws.join(".tasks")),
        "the last task gone: no .tasks left in the workspace"
    );
}

#[test]
fn cancel_keeps_branches_it_did_not_create_and_copes_with_a_hand_deleted_worktree() {
    let w = make_workspace(true);
    git(&w.repo("web"), &["branch", "feature/existing"]);
    let t =
        w.e.new_task(&NewTask {
            title: "on existing".into(),
            repos: vec!["web".into(), "api".into()],
            branch: Some("feature/existing".into()),
            ..Default::default()
        })
        .unwrap();
    fs::remove_dir_all(w.folder(&t, "api")).unwrap();
    let r = w.e.cancel(&t.id).unwrap();
    assert_eq!(
        r.branches_deleted,
        ["api: feature/existing"],
        "web's branch existed before the task"
    );
    assert_eq!(
        git(&w.repo("web"), &["branch", "--list", "feature/existing"]),
        "  feature/existing"
    );
    assert!(worktrees(&w.repo("api")).is_empty() && worktrees(&w.repo("web")).is_empty());
}

#[test]
fn cancel_of_a_folder_task_removes_only_its_worktrees() {
    let w = make_workspace(true);
    let mine = w.root.join("project");
    fs::create_dir_all(&mine).unwrap();
    write(&mine.join("plan.md"), "plan\n");
    let t =
        w.e.new_task(&NewTask {
            title: "in mine".into(),
            repos: vec!["infra".into()],
            folder: Some(mine.clone()),
            ..Default::default()
        })
        .unwrap();
    let r = w.e.cancel(&t.id).unwrap();
    assert!(!r.folder_removed);
    assert_eq!(fs::read_to_string(mine.join("plan.md")).unwrap(), "plan\n");
    assert!(!exists(&mine.join("infra")));
}

#[test]
fn cli_cancel_asks_first_then_removes_with_yes() {
    let w = make_workspace(true);
    let t = w.new_task("cli cancel", &["web"]);
    write(&w.folder(&t, "web").join("wip.txt"), "wip\n");
    let o = ts_in_task(&w, &t.id, &w.ws, &["cancel"]);
    assert_eq!(o.status.code(), Some(2));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("CONFIRM")
            && err.contains("LOST: web: 1 uncommitted change(s)")
            && err.contains("--yes"),
        "{err}"
    );
    assert!(
        w.folder(&t, "web").join("wip.txt").exists(),
        "nothing changed without --yes"
    );
    let out = text(&ts_in_task(&w, &t.id, &w.ws, &["cancel", "--yes"]));
    assert!(
        out.contains("web: worktree removed")
            && out.contains(&format!("removed {}", t.folder.display())),
        "{out}"
    );
    assert!(w.e.load().unwrap().tasks.is_empty());
}

#[test]
fn the_guard_reports_main_clones_with_changes_only_while_tasks_exist() {
    let w = make_workspace(true);
    let s = Service::new(
        Engine::new(&w.home),
        TermOpts {
            shell: "/bin/sh".into(),
            home: w.home.clone(),
            bin_dir: None,
        },
    );
    write(
        &w.repo("api").join("lib/oops.ex"),
        "edited in the main clone\n",
    );
    assert!(
        s.dirty_clones().unwrap().is_empty(),
        "no tasks: the user's own work, not ours to flag"
    );
    let t = w.new_task("guarded", &[]);
    let d = s.dirty_clones().unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(
        (d[0].repo.as_str(), d[0].changes, d[0].path.clone()),
        ("api", 1, w.repo("api"))
    );
    // Ignored files (installs, env files) and the task's own worktrees don't count.
    fs::remove_file(w.repo("api").join("lib/oops.ex")).unwrap();
    w.e.add_repo(&t.id, "web").unwrap();
    write(&w.folder(&t, "web").join("x.js"), "task work\n");
    write(&w.repo("web").join("node_modules/y/i.js"), "dep\n");
    assert!(
        s.dirty_clones().unwrap().is_empty(),
        "{:?}",
        s.dirty_clones()
    );
}

#[test]
fn skills_list_the_builtin_first_then_the_users_and_the_builtin_stays_current() {
    let w = plain_home();
    let s = Service::new(
        Engine::new(&w.home),
        TermOpts {
            shell: "/bin/sh".into(),
            home: w.home.clone(),
            bin_dir: None,
        },
    );
    let dir = skills::skills_dir(&w.home);
    let builtin = dir.join("tasklanes/SKILL.md");
    assert!(builtin.is_file(), "written when the service starts");
    write(
        &dir.join("release/SKILL.md"),
        "---\nname: release\ndescription: Cut a release\n---\nSteps\n",
    );
    write(&dir.join("Pr-review.md"), "# Review a pull request\n");
    write(&dir.join("notes.txt"), "not a skill\n");
    write(&dir.join(".hidden/SKILL.md"), "hidden\n");
    write(&dir.join("empty-dir/README.md"), "no SKILL.md\n");
    let list = s.skills();
    let got: Vec<(&str, &str, bool)> = list
        .iter()
        .map(|k| (k.name.as_str(), k.description.as_str(), k.builtin))
        .collect();
    assert_eq!(got[0].0, "tasklanes");
    assert!(got[0].2 && got[0].1.contains("tl add-repo"));
    assert_eq!(
        &got[1..],
        [
            ("Pr-review", "Review a pull request", false),
            ("release", "Cut a release", false)
        ]
    );
    assert_eq!(list[2].path, dir.join("release/SKILL.md"));
    // An edited built-in is put back; user skills are left alone.
    fs::write(&builtin, "edited\n").unwrap();
    skills::ensure_builtin(&w.home).unwrap();
    assert!(fs::read_to_string(&builtin)
        .unwrap()
        .contains("tl add-repo"));
    assert!(fs::read_to_string(dir.join("Pr-review.md"))
        .unwrap()
        .contains("Review"));
    let out = text(
        &Command::new(ts_bin())
            .arg("skills")
            .env("TL_HOME", &w.home)
            .output()
            .unwrap(),
    );
    assert!(
        out.contains("tasklanes")
            && out.contains("release")
            && out.contains(&dir.display().to_string()),
        "{out}"
    );
}

#[test]
fn a_worktree_an_agent_makes_itself_on_the_task_branch_joins_the_task() {
    let w = make_workspace(true);
    let t = w.new_task("adopt me", &[]);
    let other = w.new_task("not this one", &[]);
    // As an agent would, without tl: a worktree on the task's branch, somewhere of its choosing.
    let dir = t.folder.join("web-by-hand");
    git(
        &w.repo("web"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &t.branch,
            dir.to_str().unwrap(),
            "main",
        ],
    );
    // And one on a branch no task owns: left alone.
    let stray = w.root.join("stray");
    git(
        &w.repo("api"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "someone-else",
            stray.to_str().unwrap(),
            "main",
        ],
    );
    let got = w.e.adopt_worktrees().unwrap();
    assert_eq!(got, vec![(t.id.clone(), "web".to_string())]);
    let t2 = w.e.get_task(&t.id).unwrap();
    assert_eq!(t2.repos.len(), 1);
    let tr = &t2.repos[0];
    assert_eq!(tr.repo, "web");
    assert_eq!(
        fs::canonicalize(&tr.folder).unwrap(),
        fs::canonicalize(&dir).unwrap()
    );
    assert!(
        !tr.created_branch,
        "not known to be ours: Cancel keeps the branch"
    );
    assert!(
        fs::symlink_metadata(dir.join(".env.local"))
            .unwrap()
            .file_type()
            .is_symlink(),
        ".env.local linked as tl add-repo would"
    );
    assert!(w.e.get_task(&other.id).unwrap().repos.is_empty());
    assert!(w.e.adopt_worktrees().unwrap().is_empty(), "only once");
    // tl add-repo for the same repo now just prints the adopted worktree.
    let o = ts_in_task(&w, &t.id, &w.ws, &["add-repo", "web"]);
    assert_eq!(
        fs::canonicalize(text(&o)).unwrap(),
        fs::canonicalize(&dir).unwrap()
    );
    // Cancel removes the worktree but not the branch it didn't make.
    w.e.cancel(&t.id).unwrap();
    assert!(!dir.exists());
    assert!(git_try(
        &w.repo("web"),
        &["rev-parse", "--verify", &format!("refs/heads/{}", t.branch)]
    )
    .is_some());
}

#[test]
fn a_clones_own_worktree_in_the_workspace_is_not_a_repo_and_never_doubles_a_task() {
    let w = make_workspace(true);
    let side = w.ws.join("web-side");
    git(
        &w.repo("web"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
            "main",
        ],
    );
    w.e.init(&w.ws, &InitOpts::default()).unwrap();
    let names = |e: &Engine| -> Vec<String> {
        e.load()
            .unwrap()
            .repos
            .into_iter()
            .map(|r| r.name)
            .collect()
    };
    assert_eq!(names(&w.e), ["api", "infra", "web"]);

    // A registry from before the fix: web-side is a repo, and the task's web worktree was adopted
    // again under its name.
    let t = w.new_task("one worktree", &["web"]);
    let mut v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(w.e.reg_path()).unwrap()).unwrap();
    let mut cfg = v["repos"][2].clone();
    cfg["name"] = "web-side".into();
    cfg["path"] = side.to_str().unwrap().into();
    v["repos"].as_array_mut().unwrap().push(cfg);
    let task = &mut v["tasks"][0];
    let mut again = task["repos"][0].clone();
    again["repo"] = "web-side".into();
    again["createdBranch"] = false.into();
    task["repos"].as_array_mut().unwrap().push(again);
    fs::write(w.e.reg_path(), v.to_string()).unwrap();
    assert_eq!(w.e.get_task(&t.id).unwrap().repos.len(), 2);

    assert!(w.e.adopt_worktrees().unwrap().is_empty());
    let repos: Vec<String> =
        w.e.get_task(&t.id)
            .unwrap()
            .repos
            .into_iter()
            .map(|r| r.repo)
            .collect();
    assert_eq!(repos, ["web"]);
    assert_eq!(names(&w.e), ["api", "infra", "web"]);
    assert!(
        side.join("README.md").exists(),
        "the user's worktree is untouched"
    );
}

#[test]
fn a_task_branch_moved_onto_another_long_lived_branch_is_measured_against_that_one() {
    let w = make_workspace(true);
    let web = w.repo("web");
    // The repo's base is develop, which has moved well past main.
    git(&web, &["checkout", "-q", "-b", "develop"]);
    for i in 0..3 {
        write(&web.join(format!("dev{i}.txt")), "d\n");
        commit_all(&web, &format!("develop {i}"));
    }
    git(&web, &["push", "-q", "-u", "origin", "develop"]);
    git(&web, &["checkout", "-q", "main"]);
    let mut opts = InitOpts::default();
    opts.base.insert("web".into(), "develop".into());
    w.e.init(&w.ws, &opts).unwrap();

    // Cut from develop by tl, then reset onto main by the agent, as for a fix that targets main.
    let t = w.new_task("fix for main", &["web"]);
    let dir = w.folder(&t, "web");
    git(&dir, &["reset", "-q", "--hard", "origin/main"]);
    write(&dir.join("fix.txt"), "fix\n");
    commit_all(&dir, "the fix");

    let st = &w.e.status(&t.id).unwrap()[0];
    assert_eq!((st.base.as_str(), st.ahead, st.behind), ("main", 1, 0));
    assert_eq!(st.unpushed, 1);
    let patch = &w.e.patch(&t.id, PatchMode::All, None).unwrap()[0].patch;
    assert!(patch.contains("fix.txt") && !patch.contains("dev0.txt"));
    assert_eq!(code(w.e.remove_repo(&t.id, "web")), "HAS_COMMITS");

    git(&dir, &["push", "-q", "-u", "origin", &t.branch]);
    assert_eq!(w.e.status(&t.id).unwrap()[0].unpushed, 0);

    // Fixed with --base instead: develop stays the base however far the branch is from it.
    let t2 = w.new_task("pinned", &[]);
    let tr = w.e.add_repo_on(&t2.id, "web", Some("main")).unwrap();
    assert_eq!(tr.base.as_deref(), Some("main"));
    assert!(
        !tr.folder.join("dev0.txt").exists(),
        "cut from main, not the repo's base"
    );
    let tr = w.e.add_repo_on(&t2.id, "web", Some("develop")).unwrap();
    assert_eq!(tr.base.as_deref(), Some("develop"));
    let st = &w.e.status(&t2.id).unwrap()[0];
    assert_eq!((st.base.as_str(), st.behind), ("develop", 3));
    assert_eq!(
        code(w.e.add_repo_on(&t2.id, "web", Some("nope"))),
        "NO_BASE"
    );
}

#[test]
fn tl_info_points_to_the_workspace_notes() {
    let w = make_workspace(true);
    let t = w.new_task("notes", &[]);
    let o = ts_in_task(&w, &t.id, &w.ws, &["info"]);
    assert!(!text(&o).contains("notes       "), "none yet");
    write(&w.ws.join("AGENTS.md"), "web: the site; api: its backend\n");
    let o = ts_in_task(&w, &t.id, &w.ws, &["info"]);
    assert!(
        text(&o).contains(&format!("notes       {}", w.ws.join("AGENTS.md").display())),
        "{}",
        text(&o)
    );
}

#[test]
fn park_closes_the_terminals_and_resume_opens_one() {
    let w = make_workspace(true);
    let s = Service::new(
        Engine::new(&w.home),
        TermOpts {
            shell: "/bin/sh".into(),
            home: w.home.clone(),
            bin_dir: None,
        },
    );
    let t = s
        .create_task(
            &NewTask {
                title: "parkable".into(),
                repos: vec!["web".into()],
                ..Default::default()
            },
            true,
        )
        .unwrap()
        .task;
    s.open_term(&t.id).unwrap();
    let view = |s: &Service| {
        s.state()
            .unwrap()
            .tasks
            .into_iter()
            .find(|x| x.id == t.id)
            .unwrap()
    };
    assert_eq!(view(&s).terms.len(), 2);
    s.park(&t.id).unwrap();
    let v = view(&s);
    assert!(v.parked && v.terms.is_empty());
    assert!(w.folder(&t, "web").is_dir(), "the worktree stays");
    assert_eq!(v.repos, vec!["web".to_string()]);
    s.resume(&t.id).unwrap();
    let v = view(&s);
    assert!(!v.parked);
    assert_eq!(v.terms.len(), 1);
    s.shutdown();
}

/// `tl guard` as Claude Code runs it: the hook's JSON on stdin, a decision on stdout.
fn guard(w: &Ws, task: Option<&str>, file: &Path) -> String {
    use std::io::Write;
    let mut c = Command::new(ts_bin());
    c.arg("guard")
        .env("TL_HOME", &w.home)
        .env_remove("TL_TASK")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    if let Some(t) = task {
        c.env("TL_TASK", t);
    }
    let mut p = c.spawn().unwrap();
    let input = serde_json::json!({"tool_name": "Edit", "tool_input": {"file_path": file}});
    p.stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = p.wait_with_output().unwrap();
    assert!(o.status.success());
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn tl_guard_stops_edits_to_main_clones_and_lets_worktrees_through() {
    let w = make_workspace(true);
    let t = w.new_task("guarded edits", &["web"]);
    let main_file = w.repo("web").join("src/new-file.ts"); // need not exist yet
    let out = guard(&w, None, &main_file);
    assert!(out.contains("\"permissionDecision\":\"ask\""), "{out}");
    assert!(out.contains("tl add-repo web"), "{out}");
    let out = guard(&w, Some(&t.id), &main_file);
    assert!(out.contains("\"permissionDecision\":\"deny\""), "{out}");
    // The task's worktree, linked files, and anything outside the clones: no answer, so allowed.
    assert_eq!(
        guard(&w, Some(&t.id), &w.folder(&t, "web").join("src/a.ts")),
        ""
    );
    assert_eq!(
        guard(&w, Some(&t.id), &w.folder(&t, "web").join(".env.local")),
        ""
    );
    assert_eq!(guard(&w, None, &w.repo("web").join("CLAUDE.local.md")), "");
    assert_eq!(guard(&w, None, &w.ws.join("AGENTS.md")), "");
    assert_eq!(guard(&w, None, &w.root.join("elsewhere.txt")), "");
    // Garbage in: allowed, silently.
    let mut p = Command::new(ts_bin())
        .arg("guard")
        .env("TL_HOME", &w.home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        p.stdin.take().unwrap().write_all(b"not json").unwrap();
    }
    let o = p.wait_with_output().unwrap();
    assert!(o.status.success() && o.stdout.is_empty());
}
