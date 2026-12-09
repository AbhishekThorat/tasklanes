//! Code tasks: git worktrees per repo, status, patches, and `done`'s safety rules.
mod common;
use common::*;
use std::fs;
use tl_core::engine::{DoneOpts, InitOpts, Leftovers, NewTask, PatchMode};

#[test]
fn init_records_every_repo_rescans_the_same_workspace_and_switches_only_when_free() {
    let w = make_workspace(true);
    let reg = w.e.load().unwrap();
    let names: Vec<_> = reg
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.base.as_str()))
        .collect();
    assert_eq!(names, [("api", "main"), ("infra", "main"), ("web", "main")]);
    assert_eq!(reg.workspace.as_deref(), Some(w.ws.as_path()));
    // The same workspace again: a re-scan. Known repos keep their settings; new ones appear.
    w.e.set_base("web", "main").unwrap();
    git(&w.repo("web"), &["branch", "keep-me"]);
    git(&w.repo("web"), &["push", "-q", "origin", "keep-me"]);
    w.e.set_base("web", "keep-me").unwrap();
    let extra = w.ws.join("docs");
    git(&w.ws, &["init", "-q", "-b", "main", "docs"]);
    write(&extra.join("README.md"), "# docs\n");
    commit_all(&extra, "init");
    let reg = w.e.init(&w.ws, &InitOpts::default()).unwrap();
    let names: Vec<_> = reg
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.base.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("api", "main"),
            ("docs", "main"),
            ("infra", "main"),
            ("web", "keep-me")
        ]
    );
    // Another workspace: refused while a task has worktrees here, allowed once none do.
    let other = w.root.join("other");
    fs::create_dir_all(&other).unwrap();
    let t = w.new_task("busy", &["api"]);
    assert_eq!(
        code(w.e.init(&other, &InitOpts::default())),
        "WORKSPACE_IN_USE"
    );
    w.e.cancel(&t.id).unwrap();
    let reg = w.e.init(&other, &InitOpts::default()).unwrap();
    assert_eq!(
        (reg.workspace.as_deref(), reg.repos.len()),
        (Some(fs::canonicalize(&other).unwrap().as_path()), 0)
    );
    let mode = fs::metadata(w.e.reg_path()).unwrap().permissions();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
        0o600
    );
}

#[test]
fn base_per_repo_detected_overridable_changeable_and_validated() {
    let w = make_workspace(false);
    let api = w.repo("api");
    git(&api, &["branch", "next"]);
    git(&api, &["push", "-q", "origin", "next"]);
    git(&api, &["remote", "set-head", "origin", "next"]);
    let mut o = InitOpts::default();
    o.base.insert("infra".into(), "nope".into());
    assert_eq!(code(w.e.init(&w.ws, &o)), "NO_BASE");
    let reg = w.e.init(&w.ws, &InitOpts::default()).unwrap();
    assert_eq!(
        reg.repos.iter().find(|r| r.name == "api").unwrap().base,
        "next",
        "origin HEAD wins"
    );
    w.e.set_base("web", "main").unwrap();
    assert_eq!(code(w.e.set_base("web", "nope")), "NO_BASE");
    assert_eq!(code(w.e.set_base("web", "-x")), "BAD_BRANCH");
    assert_eq!(code(w.e.set_base("ghost", "main")), "NO_REPO");
    let t = w.new_task("on next", &["api"]);
    assert_eq!(
        git(&w.folder(&t, "api"), &["rev-parse", "HEAD"]),
        git(&api, &["rev-parse", "origin/next"])
    );
}

#[test]
fn input_validation_refuses_bad_branches_ids_repos_and_titles() {
    let w = make_workspace(true);
    let nt = |title: &str, repos: &[&str], branch: Option<&str>| {
        w.e.new_task(&NewTask {
            title: title.into(),
            repos: repos.iter().map(|s| s.to_string()).collect(),
            branch: branch.map(String::from),
            folder: None,
            ..Default::default()
        })
    };
    assert_eq!(code(nt("x", &[], Some("bad..name"))), "BAD_BRANCH");
    assert_eq!(code(nt("x", &[], Some("-rf"))), "BAD_BRANCH");
    assert_eq!(code(nt("x", &["ghost"], None)), "NO_REPO");
    assert_eq!(code(nt("   ", &[], None)), "BAD_TITLE");
    assert_eq!(code(w.e.add_repo("../../etc", "web")), "NO_TASK");
    assert_eq!(
        code(w.e.add_repo("0f8fad5b-d9cb-469f-a165-70867728950e", "web")),
        "NO_TASK"
    );
    assert!(
        w.e.load().unwrap().tasks.is_empty(),
        "nothing was registered"
    );
    let t = nt("taken", &[], Some("feature/one")).unwrap();
    assert_eq!(code(nt("again", &[], Some("feature/one"))), "BRANCH_TAKEN");
    assert_eq!(t.branch, "feature/one");
}

#[test]
fn a_task_gets_a_worktree_per_repo_on_one_branch_env_linked_nothing_installed() {
    let w = make_workspace(true);
    let t = w.new_task("Fix login: redirect", &["web", "api"]);
    assert!(
        t.branch.starts_with("task/fix-login-redirect-"),
        "{}",
        t.branch
    );
    // With a workspace, the task folder lives in it: <workspace>/.tasks/<slug>-<id6>.
    let id6 = &t.id[..6];
    assert!(
        t.owned
            && t.folder
                == w.ws
                    .join(".tasks")
                    .join(format!("fix-login-redirect-{id6}")),
        "{}",
        t.folder.display()
    );
    assert_eq!(
        fs::read_to_string(w.ws.join(".tasks/.gitignore"))
            .unwrap()
            .lines()
            .last(),
        Some("*"),
        "kept out of git"
    );
    for r in ["web", "api"] {
        let f = w.folder(&t, r);
        assert_eq!(git(&f, &["branch", "--show-current"]), t.branch);
        assert_eq!(
            git(&f, &["rev-parse", "HEAD"]),
            git(&w.repo(r), &["rev-parse", "origin/main"])
        );
        let link = fs::read_link(f.join(".env.local")).unwrap();
        assert_eq!(link, w.repo(r).join(".env.local"));
        assert_eq!(
            git_try(
                &w.repo(r),
                &["config", "--get", &format!("branch.{}.remote", t.branch)]
            ),
            None,
            "no upstream set"
        );
    }
    assert!(
        !exists(&w.folder(&t, "web").join("node_modules")),
        "installs are per task, on demand"
    );
    let st = w.e.status(&t.id).unwrap();
    assert!(
        st.iter()
            .all(|s| s.dirty.is_empty() && s.unpushed == 0 && s.ahead == 0),
        "{st:?}"
    );
}

#[test]
fn a_new_task_starts_from_origins_base_when_the_local_base_is_behind() {
    let w = make_workspace(true);
    let other = w.root.join("other");
    git(
        &w.root,
        &[
            "clone",
            "-q",
            w.origin("web").to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    write(&other.join("NEW.md"), "new on origin\n");
    commit_all(&other, "upstream change");
    git(&other, &["push", "-q", "origin", "main"]);
    git(&w.repo("web"), &["fetch", "-q", "origin"]);
    let t = w.new_task("fresh", &["web"]);
    assert!(exists(&w.folder(&t, "web").join("NEW.md")));
    assert_ne!(
        git(&w.repo("web"), &["rev-parse", "main"]),
        git(&w.folder(&t, "web"), &["rev-parse", "HEAD"])
    );
}

#[test]
fn status_reports_ahead_unpushed_and_uncommitted_and_ignores_installs_and_env_links() {
    let w = make_workspace(true);
    let t = w.new_task("status", &["web", "api"]);
    let web = w.folder(&t, "web");
    write(&web.join("src/x.js"), "x\n");
    commit_all(&web, "one");
    write(&web.join("src/y.js"), "y\n");
    commit_all(&web, "two");
    write(&web.join("README.md"), "changed\n");
    write(&web.join("untracked.txt"), "u\n");
    write(&web.join("node_modules/left-pad/index.js"), "installed\n");
    let api = w.folder(&t, "api");
    write(&api.join("lib/b.ex"), "b\n");
    commit_all(&api, "pushed");
    git(&api, &["push", "-q", "origin", &t.branch]);
    let st = w.e.status(&t.id).unwrap();
    let s = |r: &str| st.iter().find(|s| s.repo == r).unwrap().clone();
    assert_eq!(
        (s("web").ahead, s("web").unpushed, s("web").dirty.len()),
        (2, 2, 2),
        "{:?}",
        s("web")
    );
    assert_eq!(s("web").last_commit, "two");
    assert_eq!(
        (s("api").ahead, s("api").unpushed, s("api").dirty.len()),
        (1, 0, 0)
    );
}

#[test]
fn patch_applies_onto_base_and_reproduces_the_task_folder_exactly() {
    let w = make_workspace(true);
    let t = w.new_task("patch", &["web"]);
    let f = w.folder(&t, "web");
    write(&f.join("src/new.js"), "committed\n");
    commit_all(&f, "c1");
    write(&f.join("packages/a/index.js"), "export const a = 2;\n");
    fs::remove_file(f.join("packages/b/index.js")).unwrap();
    write(&f.join("bin.dat"), [0u8, 1, 2, 255, 0, 7]);
    write(&f.join("untracked/new.txt"), "untracked\n");
    let p = &w.e.patch(&t.id, PatchMode::All, None).unwrap()[0];
    let clone = w.root.join("clone");
    git(
        &w.root,
        &[
            "clone",
            "-q",
            w.origin("web").to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    let pf = w.root.join("all.patch");
    fs::write(&pf, &p.patch).unwrap();
    git(&clone, &["apply", "--binary", pf.to_str().unwrap()]);
    git(&clone, &["add", "-A"]);
    git(&f, &["add", "-A"]);
    assert_eq!(
        git(&clone, &["write-tree"]),
        git(&f, &["write-tree"]),
        "same tree as the task folder"
    );
    git(&f, &["reset", "-q"]);
    let committed = &w.e.patch(&t.id, PatchMode::Committed, Some("web")).unwrap()[0].patch;
    assert!(committed.contains("src/new.js") && !committed.contains("untracked/new.txt"));
    let unc = &w.e.patch(&t.id, PatchMode::Uncommitted, None).unwrap()[0].patch;
    assert!(unc.contains("untracked/new.txt") && !unc.contains("src/new.js"));
    assert!(w
        .e
        .patch(&t.id, PatchMode::All, Some("api"))
        .unwrap()
        .is_empty());
    assert_eq!(code("bogus".parse::<PatchMode>()), "BAD_MODE");
    assert_eq!(
        git(&f, &["status", "--porcelain"]).lines().count(),
        4,
        "patch left the index alone"
    );
}

#[test]
fn remove_repo_refused_when_dirty_or_with_commits_allowed_when_untouched() {
    let w = make_workspace(true);
    let t = w.new_task("rm", &["web", "api", "infra"]);
    write(&w.folder(&t, "web").join("x"), "x");
    assert_eq!(code(w.e.remove_repo(&t.id, "web")), "DIRTY");
    let api = w.folder(&t, "api");
    write(&api.join("y"), "y");
    commit_all(&api, "c");
    assert_eq!(code(w.e.remove_repo(&t.id, "api")), "HAS_COMMITS");
    assert_eq!(code(w.e.remove_repo(&t.id, "ghost")), "NO_REPO");
    w.e.remove_repo(&t.id, "infra").unwrap();
    assert!(!exists(&w.folder(&t, "infra")));
    assert_eq!(git(&w.repo("infra"), &["branch", "--list", &t.branch]), "");
    assert!(
        exists(&w.repo("infra").join(".env.local")),
        "the workspace's env file is untouched"
    );
    let repos: Vec<_> =
        w.e.get_task(&t.id)
            .unwrap()
            .repos
            .into_iter()
            .map(|r| r.repo)
            .collect();
    assert_eq!(repos, ["web", "api"]);
}

#[test]
fn done_refuses_while_uncommitted_or_unpushed_and_changes_nothing() {
    let w = make_workspace(true);
    let t = w.new_task("refuse", &["web", "api"]);
    write(&w.folder(&t, "web").join("wip.txt"), "wip");
    let api = w.folder(&t, "api");
    write(&api.join("c.ex"), "c");
    commit_all(&api, "local only");
    let before = fs::read(w.e.reg_path()).unwrap();
    let e = w.e.done(&t.id, DoneOpts::default()).unwrap_err();
    assert_eq!(e.code, "NOT_PUSHED");
    assert!(
        e.message.contains("web: 1 uncommitted change(s)")
            && e.message.contains("api: 1 commit(s) not pushed"),
        "{}",
        e.message
    );
    assert_eq!(
        fs::read(w.e.reg_path()).unwrap(),
        before,
        "registry unchanged"
    );
    assert!(exists(&w.folder(&t, "web").join("wip.txt")) && exists(&api));
    let chk = w.e.done_check(&t.id).unwrap();
    assert_eq!(chk.risks.len(), 2);
    assert!(chk.leftovers.is_empty(), "worktrees are not leftovers");
}

#[test]
fn done_on_a_pushed_task_removes_worktrees_installs_branch_and_folder() {
    let w = make_workspace(true);
    let t = w.new_task("pushed", &["api"]);
    let api = w.folder(&t, "api");
    write(&api.join("c.ex"), "c");
    commit_all(&api, "c");
    git(&api, &["push", "-q", "origin", &t.branch]);
    write(&api.join("deps/phoenix/mix.exs"), "installed dep\n");
    let r = w.e.done(&t.id, DoneOpts::default()).unwrap();
    assert_eq!(r.repos.len(), 1);
    assert_eq!(
        (r.repos[0].branch, r.repos[0].reason.as_deref()),
        ("deleted", None)
    );
    assert!(r.folder_removed && !exists(&t.folder));
    assert_eq!(git(&w.repo("api"), &["branch", "--list", &t.branch]), "");
    assert!(
        git_try(
            &w.repo("api"),
            &["rev-parse", &format!("origin/{}", t.branch)]
        )
        .is_some(),
        "pushed branch stays on origin"
    );
    assert!(worktrees(&w.repo("api")).is_empty());
    assert!(w.e.load().unwrap().tasks.is_empty());
}

#[test]
fn done_force_keeps_unpushed_branches_and_saves_uncommitted_work_under_refs_tasks() {
    let w = make_workspace(true);
    let t = w.new_task("force", &["web", "infra"]);
    let infra = w.folder(&t, "infra");
    for i in 0..3 {
        write(&infra.join(format!("k8s/{i}.yaml")), "x");
        commit_all(&infra, &format!("c{i}"));
    }
    let web = w.folder(&t, "web");
    write(&web.join("wip/new.txt"), "uncommitted\n");
    write(&web.join("README.md"), "edited\n");
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: true,
                leftovers: None,
            },
        )
        .unwrap();
    let get = |n: &str| r.repos.iter().find(|x| x.repo == n).unwrap();
    assert_eq!(
        (get("infra").branch, get("infra").reason.as_deref()),
        ("kept", Some("3 commit(s) not pushed"))
    );
    assert_eq!(
        git(
            &w.repo("infra"),
            &["rev-list", "--count", &format!("main..{}", t.branch)]
        ),
        "3"
    );
    let sref = get("web").safety_ref.clone().unwrap();
    assert_eq!(sref, format!("refs/tasks/{}/web", t.id));
    let files = git(&w.repo("web"), &["ls-tree", "-r", "--name-only", &sref]);
    assert!(files.contains("wip/new.txt"));
    assert_eq!(
        git(&w.repo("web"), &["show", &format!("{sref}:README.md")]),
        "edited"
    );
    assert!(!exists(&t.folder) && worktrees(&w.repo("web")).is_empty());
}

#[test]
fn done_force_saves_deletions_renames_symlinks_binaries_and_exec_bits_exactly() {
    let w = make_workspace(true);
    let t = w.new_task("exact", &["web"]);
    let f = w.folder(&t, "web");
    git(&f, &["mv", "packages/a/index.js", "packages/a/main.js"]);
    fs::remove_file(f.join("packages/b/index.js")).unwrap();
    write(&f.join("bin.dat"), [0u8, 159, 146, 150, 0]);
    write(&f.join("run.sh"), "#!/bin/sh\necho hi\n");
    fs::set_permissions(
        f.join("run.sh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    std::os::unix::fs::symlink("packages/a/main.js", f.join("link.js")).unwrap();
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: true,
                leftovers: None,
            },
        )
        .unwrap();
    let sref = r.repos[0].safety_ref.clone().unwrap();
    let ls = git(&w.repo("web"), &["ls-tree", "-r", &sref]);
    let mode = |p: &str| {
        ls.lines()
            .find(|l| l.ends_with(&format!("\t{p}")))
            .map(|l| l.split(' ').next().unwrap().to_string())
    };
    assert_eq!(mode("run.sh").as_deref(), Some("100755"));
    assert_eq!(mode("link.js").as_deref(), Some("120000"));
    assert_eq!(mode("packages/a/main.js").as_deref(), Some("100644"));
    assert_eq!(mode("packages/a/index.js"), None, "rename saved as rename");
    assert_eq!(mode("packages/b/index.js"), None, "deletion saved");
    let blob = std::process::Command::new("git")
        .arg("-C")
        .arg(w.repo("web"))
        .args(["cat-file", "blob", &format!("{sref}:bin.dat")])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(blob, [0u8, 159, 146, 150, 0]);
    assert_eq!(
        git(&w.repo("web"), &["rev-parse", &format!("{sref}^")]),
        git(&w.repo("web"), &["rev-parse", "origin/main"])
    );
}

#[test]
fn a_branch_merged_into_base_counts_as_pushed() {
    let w = make_workspace(true);
    let t = w.new_task("merged", &["infra"]);
    let f = w.folder(&t, "infra");
    write(&f.join("k8s/x.yaml"), "x");
    commit_all(&f, "x");
    git(&w.repo("infra"), &["merge", "-q", "--ff-only", &t.branch]);
    assert_eq!(w.e.status(&t.id).unwrap()[0].unpushed, 0);
    let r = w.e.done(&t.id, DoneOpts::default()).unwrap();
    assert_eq!(r.repos[0].branch, "deleted");
}

#[test]
fn a_branch_pushed_then_committed_again_is_refused_and_force_keeps_that_commit() {
    let w = make_workspace(true);
    let t = w.new_task("again", &["api"]);
    let f = w.folder(&t, "api");
    write(&f.join("a"), "a");
    commit_all(&f, "pushed");
    git(&f, &["push", "-q", "origin", &t.branch]);
    write(&f.join("b"), "b");
    commit_all(&f, "unpushed");
    assert_eq!(code(w.e.done(&t.id, DoneOpts::default())), "NOT_PUSHED");
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: true,
                leftovers: None,
            },
        )
        .unwrap();
    assert_eq!(
        (r.repos[0].branch, r.repos[0].reason.as_deref()),
        ("kept", Some("1 commit(s) not pushed"))
    );
    assert_eq!(
        git(&w.repo("api"), &["log", "-1", "--format=%s", &t.branch]),
        "unpushed"
    );
}

#[test]
fn a_branch_that_existed_before_the_task_is_never_deleted() {
    let w = make_workspace(true);
    git(&w.repo("web"), &["branch", "feature/pre"]);
    let t =
        w.e.new_task(&NewTask {
            title: "pre".into(),
            repos: vec!["web".into()],
            branch: Some("feature/pre".into()),
            folder: None,
            ..Default::default()
        })
        .unwrap();
    assert!(!t.repos[0].created_branch);
    let r = w.e.done(&t.id, DoneOpts::default()).unwrap();
    assert_eq!(
        r.repos[0].reason.as_deref(),
        Some("branch existed before the task")
    );
    assert_eq!(
        git(&w.repo("web"), &["branch", "--list", "feature/pre"]),
        "  feature/pre"
    );
}

#[test]
fn a_branch_checked_out_in_the_workspace_is_refused_and_the_half_made_task_rolled_back() {
    let w = make_workspace(true);
    git(&w.repo("web"), &["switch", "-q", "-c", "feature/mine"]);
    let r = w.e.new_task(&NewTask {
        title: "clash".into(),
        repos: vec!["api".into(), "web".into()],
        branch: Some("feature/mine".into()),
        folder: None,
        ..Default::default()
    });
    assert_eq!(code(r), "BRANCH_IN_USE");
    assert_eq!(
        git(&w.repo("api"), &["branch", "--list", "feature/mine"]),
        "",
        "api branch made for it was deleted"
    );
    assert!(worktrees(&w.repo("api")).is_empty());
    assert_eq!(
        git(&w.repo("web"), &["branch", "--show-current"]),
        "feature/mine",
        "workspace untouched"
    );
    assert!(w.e.load().unwrap().tasks.is_empty());
    assert!(
        fs::read_dir(w.home.join("tasks")).unwrap().next().is_none(),
        "no folder left behind"
    );
    assert!(
        !exists(&w.ws.join(".tasks")),
        "nor an empty .tasks in the workspace"
    );
}

#[test]
fn done_archives_files_worth_keeping_and_removes_installs_with_the_worktree() {
    let w = make_workspace(true);
    let t = w.new_task("keep", &["web"]);
    let f = w.folder(&t, "web");
    write(&f.join("CLAUDE.local.md"), "my notes\n");
    write(&f.join("node_modules/x/index.js"), "dep\n");
    write(&f.join("dist/app.js"), "built\n");
    let r = w.e.done(&t.id, DoneOpts::default()).unwrap();
    let arch = r.repos[0].archived.clone().unwrap();
    assert_eq!(
        fs::read_to_string(arch.join("CLAUDE.local.md")).unwrap(),
        "my notes\n"
    );
    assert!(!exists(&arch.join("node_modules")));
    assert!(!exists(&f) && !exists(&t.folder));
    assert!(
        exists(&w.ws.join("web/node_modules/.marker")),
        "the workspace's own install is untouched"
    );
}

#[test]
fn harness_files_at_the_task_root_need_a_choice_and_archive_keeps_them() {
    let w = make_workspace(true);
    let t = w.new_task("root files", &["web"]);
    write(
        &t.folder.join(".claude/settings.local.json"),
        "{\"allow\":[]}\n",
    );
    write(&t.folder.join("notes.md"), "todo\n");
    let chk = w.e.done_check(&t.id).unwrap();
    assert_eq!(chk.leftovers, [".claude", "notes.md"]);
    assert_eq!(code(w.e.done(&t.id, DoneOpts::default())), "LEFTOVERS");
    assert!(exists(&w.folder(&t, "web")), "a refusal removes nothing");
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: false,
                leftovers: Some(Leftovers::Archive),
            },
        )
        .unwrap();
    let a = r.archived.unwrap();
    assert_eq!(a, w.home.join("archive").join(&t.id).join("_task"));
    assert_eq!(
        fs::read_to_string(a.join(".claude/settings.local.json")).unwrap(),
        "{\"allow\":[]}\n"
    );
    assert_eq!(fs::read_to_string(a.join("notes.md")).unwrap(), "todo\n");
    assert!(!exists(&t.folder));
}

#[test]
fn the_workspace_repos_are_untouched_by_task_work() {
    let w = make_workspace(true);
    let heads: Vec<String> = ["web", "api", "infra"]
        .iter()
        .map(|r| git(&w.repo(r), &["rev-parse", "HEAD"]))
        .collect();
    let t = w.new_task("busy", &["web", "api", "infra"]);
    for r in ["web", "api", "infra"] {
        let f = w.folder(&t, r);
        write(&f.join("work.txt"), r);
        commit_all(&f, "work");
        write(&f.join("wip.txt"), "wip");
    }
    w.e.done(
        &t.id,
        DoneOpts {
            force: true,
            leftovers: None,
        },
    )
    .unwrap();
    for (i, r) in ["web", "api", "infra"].iter().enumerate() {
        let d = w.repo(r);
        assert_eq!(git(&d, &["branch", "--show-current"]), "main");
        assert_eq!(git(&d, &["rev-parse", "HEAD"]), heads[i]);
        assert_eq!(git(&d, &["status", "--porcelain"]), "", "{r} is clean");
        assert!(git(&d, &["worktree", "list", "--porcelain"])
            .lines()
            .all(|l| !l.starts_with("prunable")));
    }
}

#[test]
fn agent_files_are_linked_from_the_main_clone_and_never_block_done() {
    let w = make_workspace(true);
    let clone = w.repo("web");
    // Not committed: personal instructions and "always allow" permissions in the main clone.
    write(&clone.join("CLAUDE.local.md"), "use pnpm\n");
    write(
        &clone.join(".claude/settings.local.json"),
        "{\"permissions\":{}}\n",
    );
    let t = w.new_task("agent files", &["web"]);
    let f = w.folder(&t, "web");
    for p in ["CLAUDE.local.md", ".claude/settings.local.json"] {
        assert_eq!(
            fs::read_link(f.join(p)).unwrap(),
            clone.join(p),
            "{p} linked"
        );
    }
    assert!(
        !exists(&f.join("AGENTS.local.md")),
        "only files the clone has are linked"
    );
    // A grant made inside the task lands in the main clone, so every task shares it.
    write(
        &f.join(".claude/settings.local.json"),
        "{\"permissions\":{\"allow\":[\"Bash(yarn test)\"]}}\n",
    );
    assert!(
        fs::read_to_string(clone.join(".claude/settings.local.json"))
            .unwrap()
            .contains("yarn test")
    );
    let st = w.e.status(&t.id).unwrap();
    assert!(
        st[0].dirty.is_empty(),
        "links aren't the task's changes: {:?}",
        st[0].dirty
    );

    // A harness that rewrites the file (write + rename) replaces the link with its own copy:
    // still not a change, archived at Done, and never blocks it.
    fs::remove_file(f.join("CLAUDE.local.md")).unwrap();
    write(&f.join("CLAUDE.local.md"), "use pnpm\nrun tests with -w\n");
    assert!(w.e.status(&t.id).unwrap()[0].dirty.is_empty());
    w.e.done(&t.id, DoneOpts::default()).unwrap();
    assert!(!exists(&f));
    let saved = w
        .home
        .join("archive")
        .join(&t.id)
        .join("web/CLAUDE.local.md");
    assert_eq!(
        fs::read_to_string(saved).unwrap(),
        "use pnpm\nrun tests with -w\n"
    );
    assert_eq!(
        fs::read_to_string(clone.join("CLAUDE.local.md")).unwrap(),
        "use pnpm\n",
        "main clone's copy untouched"
    );
    assert!(
        exists(&clone.join(".claude/settings.local.json")),
        "the linked file itself is never removed"
    );
}

/// Origin's main gains the task's commits (a merged PR) while the clone's copy of it stays old.
fn merge_behind_clones_back(w: &Ws, t: &tl_core::engine::Task, repo: &str) -> String {
    let clone = w.repo(repo);
    let old = git(&clone, &["rev-parse", "refs/remotes/origin/main"]);
    git(&w.folder(t, repo), &["push", "-q", "origin", "HEAD:main"]);
    git(&clone, &["update-ref", "refs/remotes/origin/main", &old]);
    old
}

#[test]
fn a_merged_branch_has_no_diff_and_done_passes_once_the_stale_base_is_fetched() {
    let w = make_workspace(true);
    let t = w.new_task("merged", &["web"]);
    let web = w.folder(&t, "web");
    write(&web.join("src/m.js"), "merged\n");
    commit_all(&web, "feature");
    let main_before = git(&w.repo("web"), &["rev-parse", "main"]);
    let old = merge_behind_clones_back(&w, &t, "web");

    let patch = w.e.patch(&t.id, PatchMode::All, None).unwrap();
    assert_eq!(
        patch[0].patch, "",
        "diff is empty once origin/main is fetched"
    );
    assert_ne!(
        git(&w.repo("web"), &["rev-parse", "refs/remotes/origin/main"]),
        old
    );
    assert_eq!(
        git(&w.repo("web"), &["rev-parse", "main"]),
        main_before,
        "local main untouched"
    );
    assert_eq!(w.e.status(&t.id).unwrap()[0].unpushed, 0);
    assert!(w.e.done(&t.id, DoneOpts::default()).is_ok());
}

#[test]
fn done_fetches_even_inside_the_throttle_window() {
    let w = make_workspace(true);
    let t = w.new_task("merged-late", &["web"]);
    let web = w.folder(&t, "web");
    write(&web.join("src/m.js"), "merged\n");
    commit_all(&web, "feature");
    w.e.status(&t.id).unwrap(); // fetches now; the next throttled call would not
    merge_behind_clones_back(&w, &t, "web");
    assert_eq!(
        w.e.status(&t.id).unwrap()[0].unpushed,
        1,
        "throttled: still the old base"
    );
    assert!(
        w.e.done(&t.id, DoneOpts::default()).is_ok(),
        "done fetches regardless"
    );
}

#[test]
fn a_failed_fetch_keeps_the_old_base_and_reports_why() {
    let w = make_workspace(true);
    let t = w.new_task("offline", &["web"]);
    let first = w.e.status(&t.id).unwrap().remove(0);
    assert!(first.fetch_error.is_none());
    let fetched = first.fetched_at.expect("a successful fetch is recorded");
    let before = w.e.patch(&t.id, PatchMode::All, None).unwrap();

    git(
        &w.repo("web"),
        &["remote", "set-url", "origin", "/no/such/origin"],
    );
    assert!(w.e.sync_task(&t.id, true, &|_| {}).unwrap());
    let st = w.e.status(&t.id).unwrap().remove(0);
    assert!(
        st.fetch_error.as_deref().is_some_and(|e| !e.is_empty()),
        "{st:?}"
    );
    assert_eq!(st.fetched_at, Some(fetched), "last success is kept");
    assert!(st.base_date.is_some());
    assert_eq!(
        w.e.patch(&t.id, PatchMode::All, None).unwrap()[0].patch,
        before[0].patch
    );
}

#[test]
fn fetches_are_throttled_but_an_explicit_refresh_always_runs() {
    let w = make_workspace(true);
    let t = w.new_task("throttle", &["web"]);
    let other = w.root.join("other");
    git(
        &w.root,
        &[
            "clone",
            "-q",
            w.origin("web").to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    let tip = |w: &Ws| git(&w.repo("web"), &["rev-parse", "refs/remotes/origin/main"]);
    let push_upstream = |name: &str| {
        write(&other.join(name), "x\n");
        commit_all(&other, name);
        git(&other, &["push", "-q", "origin", "main"]);
    };

    assert!(
        w.e.sync_task(&t.id, false, &|_| {}).unwrap(),
        "first call fetches"
    );
    push_upstream("one.txt");
    let seen = tip(&w);
    w.e.status(&t.id).unwrap();
    w.e.patch(&t.id, PatchMode::All, None).unwrap();
    assert_eq!(tip(&w), seen, "inside the window: no second fetch");
    assert!(w.e.sync_task(&t.id, true, &|_| {}).unwrap());
    assert_ne!(tip(&w), seen, "an explicit refresh fetches");
}

#[test]
fn done_finishes_when_the_worktree_folder_was_deleted_by_hand() {
    let w = make_workspace(true);
    let t = w.new_task("gone", &["web"]);
    fs::remove_dir_all(w.folder(&t, "web")).unwrap();
    let st = w.e.status(&t.id).unwrap().remove(0);
    assert_eq!((st.dirty.len(), st.unpushed), (0, 0));
    assert!(w.e.done(&t.id, DoneOpts::default()).is_ok());
    assert!(w.e.get_task(&t.id).is_err());
}

#[test]
fn a_missing_worktree_still_blocks_done_while_its_branch_holds_unpushed_commits() {
    let w = make_workspace(true);
    let t = w.new_task("gone-unpushed", &["web"]);
    let web = w.folder(&t, "web");
    write(&web.join("src/u.js"), "u\n");
    commit_all(&web, "only here");
    fs::remove_dir_all(&web).unwrap();
    assert_eq!(code(w.e.done(&t.id, DoneOpts::default())), "NOT_PUSHED");
    assert!(ref_exists_in(&w.repo("web"), &t.branch));
}

fn ref_exists_in(dir: &std::path::Path, branch: &str) -> bool {
    git_try(
        dir,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_some()
}
