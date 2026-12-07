//! Tasks that aren't code: no workspace, no repos. A scratch folder the tool owns, or the user's
//! own folder that the tool must never delete. Plus mixing them with repos, finding the task
//! from inside its folder, and reading an older registry.
mod common;
use common::*;
use std::fs;
use std::path::PathBuf;
use ts_core::engine::{DoneOpts, Engine, Leftovers, NewTask};

fn scratch(w: &Ws, title: &str) -> ts_core::Task {
    w.e.new_task(&NewTask {
        title: title.into(),
        ..Default::default()
    })
    .unwrap()
}

fn in_folder(
    w: &Ws,
    title: &str,
    folder: &std::path::Path,
    repos: &[&str],
) -> ts_core::Result<ts_core::Task> {
    w.e.new_task(&NewTask {
        title: title.into(),
        folder: Some(folder.to_path_buf()),
        repos: repos.iter().map(|s| s.to_string()).collect(),
        branch: None,
        ..Default::default()
    })
}

#[test]
fn a_plain_task_needs_no_setup_at_all() {
    let w = plain_home();
    assert!(!exists(&w.home), "nothing exists before the first task");
    let t = scratch(&w, "Write the Q3 report");
    assert!(t.owned && t.repos.is_empty());
    assert_eq!(t.folder, w.home.join("tasks").join(&t.id));
    assert!(t.folder.is_dir());
    let mode = |p: &std::path::Path| {
        std::os::unix::fs::PermissionsExt::mode(&fs::metadata(p).unwrap().permissions()) & 0o777
    };
    assert_eq!(
        (mode(&w.home), mode(&t.folder)),
        (0o700, 0o700),
        "private folders"
    );
    assert!(w.e.status(&t.id).unwrap().is_empty());
    assert!(w
        .e
        .patch(&t.id, ts_core::PatchMode::All, None)
        .unwrap()
        .is_empty());
    let reg = w.e.load().unwrap();
    assert_eq!(
        (reg.version, reg.workspace.clone(), reg.tasks.len()),
        (3, None, 1)
    );
    assert_eq!(
        code(w.e.add_repo(&t.id, "web")),
        "NO_REPO",
        "no workspace, so no repos to add"
    );
}

#[test]
fn done_on_an_empty_scratch_folder_asks_nothing_and_removes_it() {
    let w = plain_home();
    let t = scratch(&w, "quick question");
    let chk = w.e.done_check(&t.id).unwrap();
    assert!(chk.risks.is_empty() && chk.leftovers.is_empty() && chk.owned);
    let r = w.e.done(&t.id, DoneOpts::default()).unwrap();
    assert!(r.folder_removed && r.archived.is_none() && r.deleted.is_empty());
    assert!(!exists(&t.folder));
    assert!(w.e.load().unwrap().tasks.is_empty());
    assert!(
        !exists(&w.home.join("archive").join(&t.id)),
        "nothing to archive"
    );
}

#[test]
fn done_on_a_scratch_folder_with_files_asks_and_archive_moves_them_intact() {
    let w = plain_home();
    let t = scratch(&w, "research");
    write(&t.folder.join("notes.md"), "# findings\n");
    write(&t.folder.join("data/raw.csv"), "a,b\n1,2\n");
    write(&t.folder.join(".claude/settings.local.json"), "{}\n");
    std::os::unix::fs::symlink("notes.md", t.folder.join("latest")).unwrap();
    let chk = w.e.done_check(&t.id).unwrap();
    assert_eq!(chk.leftovers, [".claude", "data", "latest", "notes.md"]);
    let e = w.e.done(&t.id, DoneOpts::default()).unwrap_err();
    assert_eq!(e.code, "LEFTOVERS");
    assert!(
        e.message.contains("4 item(s)") && e.message.contains("notes.md"),
        "{}",
        e.message
    );
    assert!(
        exists(&t.folder.join("notes.md")),
        "a refusal changes nothing"
    );
    assert_eq!(w.e.load().unwrap().tasks.len(), 1);
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: false,
                leftovers: Some(Leftovers::Archive),
            },
        )
        .unwrap();
    let a = r.archived.clone().unwrap();
    assert_eq!(
        fs::read_to_string(a.join("notes.md")).unwrap(),
        "# findings\n"
    );
    assert_eq!(
        fs::read_to_string(a.join("data/raw.csv")).unwrap(),
        "a,b\n1,2\n"
    );
    assert_eq!(
        fs::read_link(a.join("latest")).unwrap(),
        PathBuf::from("notes.md"),
        "links stay links"
    );
    assert!(r.folder_removed && !exists(&t.folder));
}

#[test]
fn done_with_delete_removes_files_but_never_follows_links_out_of_the_folder() {
    let w = plain_home();
    let outside = w.root.join("precious");
    write(&outside.join("keep.txt"), "do not touch\n");
    let t = scratch(&w, "throwaway");
    write(&t.folder.join("scratch.txt"), "x");
    std::os::unix::fs::symlink(&outside, t.folder.join("link-to-precious")).unwrap();
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: false,
                leftovers: Some(Leftovers::Delete),
            },
        )
        .unwrap();
    assert_eq!(r.deleted, ["link-to-precious", "scratch.txt"]);
    assert!(r.archived.is_none() && !exists(&t.folder));
    assert_eq!(
        fs::read_to_string(outside.join("keep.txt")).unwrap(),
        "do not touch\n"
    );
    assert!(!exists(&w.home.join("archive").join(&t.id)));
}

#[test]
fn a_folder_task_works_in_your_folder_and_done_never_deletes_it() {
    let w = plain_home();
    let mine = w.root.join("Documents/report");
    write(&mine.join("draft.docx"), "draft");
    let t = in_folder(&w, "Report", &mine, &[]).unwrap();
    assert!(!t.owned);
    assert_eq!(t.folder, fs::canonicalize(&mine).unwrap());
    let chk = w.e.done_check(&t.id).unwrap();
    assert!(
        chk.leftovers.is_empty(),
        "your files are not the tool's to archive or delete"
    );
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: false,
                leftovers: Some(Leftovers::Delete),
            },
        )
        .unwrap();
    assert!(!r.folder_removed && r.deleted.is_empty());
    assert_eq!(
        fs::read_to_string(mine.join("draft.docx")).unwrap(),
        "draft",
        "even --delete leaves your folder alone"
    );
    assert!(w.e.load().unwrap().tasks.is_empty());
}

#[test]
fn folder_tasks_are_validated() {
    let w = plain_home();
    assert_eq!(
        code(in_folder(&w, "x", &w.root.join("missing"), &[])),
        "NO_FOLDER"
    );
    let file = w.root.join("file.txt");
    write(&file, "x");
    assert_eq!(code(in_folder(&w, "x", &file, &[])), "NO_FOLDER");
    let dir = w.root.join("shared");
    fs::create_dir_all(&dir).unwrap();
    in_folder(&w, "first", &dir, &[]).unwrap();
    assert_eq!(code(in_folder(&w, "second", &dir, &[])), "FOLDER_TAKEN");
    let via_link = w.root.join("alias");
    std::os::unix::fs::symlink(&dir, &via_link).unwrap();
    assert_eq!(
        code(in_folder(&w, "third", &via_link, &[])),
        "FOLDER_TAKEN",
        "the same folder through a link"
    );
    fs::create_dir_all(w.home.join("tasks")).unwrap();
    assert_eq!(
        code(in_folder(&w, "inside", &w.home.join("tasks"), &[])),
        "BAD_FOLDER"
    );
    assert_eq!(w.e.load().unwrap().tasks.len(), 1);
}

#[test]
fn a_folder_task_can_hold_worktrees_and_done_removes_only_those() {
    let w = make_workspace(true);
    let mine = w.root.join("my-feature");
    write(&mine.join("plan.md"), "the plan\n");
    let t = in_folder(&w, "feature", &mine, &["web"]).unwrap();
    let f = mine.join("web");
    assert_eq!(git(&f, &["branch", "--show-current"]), t.branch);
    write(&f.join("src/x.js"), "x");
    commit_all(&f, "x");
    git(&f, &["push", "-q", "origin", &t.branch]);
    let r = w.e.done(&t.id, DoneOpts::default()).unwrap();
    assert_eq!(r.repos[0].branch, "deleted");
    assert!(!exists(&f), "the worktree goes");
    assert_eq!(
        fs::read_to_string(mine.join("plan.md")).unwrap(),
        "the plan\n",
        "your files stay"
    );
    assert!(!r.folder_removed);
}

#[test]
fn a_folder_task_refuses_a_repo_whose_folder_name_is_taken() {
    let w = make_workspace(true);
    let mine = w.root.join("busy");
    write(&mine.join("web/mine.txt"), "not a worktree");
    let r = in_folder(&w, "clash", &mine, &["web"]);
    assert_eq!(code(r), "FOLDER_EXISTS");
    assert_eq!(
        fs::read_to_string(mine.join("web/mine.txt")).unwrap(),
        "not a worktree"
    );
    assert!(w.e.load().unwrap().tasks.is_empty(), "rolled back");
    assert!(exists(&mine), "rollback never deletes your folder");
}

#[test]
fn a_plain_task_can_grow_repos_later_and_done_asks_about_both_kinds_of_risk() {
    let w = make_workspace(true);
    let t = scratch(&w, "started as notes");
    write(&t.folder.join("notes.md"), "n");
    w.e.add_repo(&t.id, "api").unwrap();
    let api = t.folder.join("api");
    write(&api.join("wip.ex"), "wip");
    let chk = w.e.done_check(&t.id).unwrap();
    assert_eq!(chk.risks.len(), 1);
    assert_eq!(chk.leftovers, ["notes.md"]);
    assert_eq!(
        code(w.e.done(
            &t.id,
            DoneOpts {
                force: false,
                leftovers: Some(Leftovers::Archive)
            }
        )),
        "NOT_PUSHED"
    );
    assert_eq!(
        code(w.e.done(
            &t.id,
            DoneOpts {
                force: true,
                leftovers: None
            }
        )),
        "LEFTOVERS"
    );
    assert!(
        exists(&api.join("wip.ex")),
        "neither refusal touched anything"
    );
    let r =
        w.e.done(
            &t.id,
            DoneOpts {
                force: true,
                leftovers: Some(Leftovers::Archive),
            },
        )
        .unwrap();
    assert!(r.repos[0].safety_ref.is_some());
    assert!(exists(&r.archived.unwrap().join("notes.md")));
    assert!(!exists(&t.folder));
}

#[test]
fn the_task_is_found_from_any_folder_inside_it_innermost_first() {
    let w = make_workspace(true);
    let outer_dir = w.root.join("outer");
    fs::create_dir_all(outer_dir.join("deep/er")).unwrap();
    let outer = in_folder(&w, "outer", &outer_dir, &[]).unwrap();
    let inner = in_folder(&w, "inner", &outer_dir.join("deep"), &[]).unwrap();
    let code_task = w.new_task("code", &["web"]);
    let r = |p: &std::path::Path| w.e.resolve_task(None, p).unwrap();
    assert_eq!(r(&outer_dir), outer.id);
    assert_eq!(r(&outer_dir.join("deep/er")), inner.id);
    assert_eq!(r(&code_task.folder.join("web/packages/a")), code_task.id);
    assert_eq!(code(w.e.resolve_task(None, &w.root)), "NO_TASK");
    assert_eq!(
        w.e.resolve_task(Some(&code_task.id[..6]), &w.root).unwrap(),
        code_task.id
    );
    assert_eq!(
        w.e.resolve_task(Some(&code_task.branch), &w.root).unwrap(),
        code_task.id
    );
    assert_eq!(
        code(w.e.resolve_task(Some("abc"), &w.root)),
        "NO_TASK",
        "prefixes need 4+ characters"
    );
}

#[test]
fn a_version_2_registry_is_read_and_upgraded_on_the_next_write() {
    let w = make_workspace(true);
    let t = w.new_task("old", &["web"]);
    // Rewrite the registry as the v4 TypeScript engine wrote it.
    let mut v: serde_json::Value =
        serde_json::from_slice(&fs::read(w.e.reg_path()).unwrap()).unwrap();
    v["version"] = 2.into();
    for t in v["tasks"].as_array_mut().unwrap() {
        let o = t.as_object_mut().unwrap();
        o.remove("folder");
        o.remove("owned");
    }
    fs::write(w.e.reg_path(), serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let e = Engine::new(&w.home);
    let got = e.get_task(&t.id).unwrap();
    // v2 tasks all lived in <home>/tasks/<id>, as scratch folders; their repos carry over.
    assert_eq!(
        (got.folder.clone(), got.owned),
        (w.home.join("tasks").join(&t.id), true)
    );
    assert_eq!(
        (got.repos.len(), got.description.clone(), got.cwd.clone()),
        (1, None, None)
    );
    scratch(&w, "a write");
    let after: serde_json::Value =
        serde_json::from_slice(&fs::read(w.e.reg_path()).unwrap()).unwrap();
    assert_eq!(after["version"], 3);
    let v9 = serde_json::json!({"version": 9, "tasks": []});
    fs::write(w.e.reg_path(), v9.to_string()).unwrap();
    assert_eq!(code(e.load()), "OLD_REGISTRY");
    fs::write(w.e.reg_path(), "{not json").unwrap();
    assert_eq!(code(e.load()), "BAD_REGISTRY");
}

#[test]
fn a_workspace_can_be_attached_after_plain_tasks_exist() {
    let w = make_workspace(false);
    let t = scratch(&w, "before repos");
    w.e.init(&w.ws, &Default::default()).unwrap();
    assert_eq!(w.e.load().unwrap().tasks.len(), 1, "existing tasks survive");
    w.e.add_repo(&t.id, "infra").unwrap();
    assert!(t.folder.join("infra/README.md").exists());
}
