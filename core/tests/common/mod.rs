//! Shared fixtures: an isolated throwaway workspace (3 repos with bare origins) per test.
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Once;
use tl_core::engine::{Engine, InitOpts, NewTask, Task};
use tl_core::error::Result;

static ISOLATE: Once = Once::new();

/// Keep the user's git config (hooks, signing, aliases) out of every test.
pub fn isolate() {
    ISOLATE.call_once(|| {
        for (k, v) in [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "tl"),
            ("GIT_AUTHOR_EMAIL", "ts@example.invalid"),
            ("GIT_COMMITTER_NAME", "tl"),
            ("GIT_COMMITTER_EMAIL", "ts@example.invalid"),
        ] {
            std::env::set_var(k, v);
        }
        std::env::remove_var("TL_HOME");
        std::env::remove_var("TL_TASK");
    });
}

pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

pub fn git_try(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

pub fn write(p: &Path, s: impl AsRef<[u8]>) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

pub fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

pub fn commit_all(dir: &Path, msg: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", msg]);
}

pub fn code<T: std::fmt::Debug>(r: Result<T>) -> &'static str {
    match r {
        Ok(v) => panic!("expected a refusal, got Ok({v:?})"),
        Err(e) => e.code,
    }
}

pub fn temp_root(prefix: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    std::fs::canonicalize(p).unwrap()
}

pub const REPOS: [(&str, &[(&str, &str)]); 3] = [
    (
        "web",
        &[
            (
                "package.json",
                "{\"name\":\"web\",\"private\":true,\"workspaces\":[\"packages/*\"]}\n",
            ),
            ("yarn.lock", "lock-v1\n"),
            (
                ".gitignore",
                "node_modules/\n.env.local\ndist/\nCLAUDE.local.md\n",
            ),
            ("README.md", "# web\n"),
            ("packages/a/index.js", "export const a = 1;\n"),
            ("packages/b/index.js", "export const b = 2;\n"),
        ],
    ),
    (
        "api",
        &[
            ("mix.exs", "defmodule Api.MixProject do end\n"),
            ("mix.lock", "%{}\n"),
            (".gitignore", "_build/\ndeps/\n.env.local\n"),
            ("README.md", "# api\n"),
            ("lib/api.ex", "defmodule Api do end\n"),
        ],
    ),
    (
        "infra",
        &[
            (".gitignore", ".env.local\n"),
            ("README.md", "# infra\n"),
            ("k8s/deploy.yaml", "kind: Deployment\n"),
        ],
    ),
];

pub struct Ws {
    pub root: PathBuf,
    pub home: PathBuf,
    pub ws: PathBuf,
    pub e: Engine,
}

impl Ws {
    pub fn repo(&self, n: &str) -> PathBuf {
        self.ws.join(n)
    }
    pub fn origin(&self, n: &str) -> PathBuf {
        self.root.join("origins").join(format!("{n}.git"))
    }
    pub fn new_task(&self, title: &str, repos: &[&str]) -> Task {
        self.e
            .new_task(&NewTask {
                title: title.into(),
                repos: repos.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            })
            .unwrap()
    }
    pub fn folder(&self, t: &Task, repo: &str) -> PathBuf {
        t.folder.join(repo)
    }
    pub fn cli(&self, cwd: &Path, args: &[&str]) -> Output {
        cli(cwd, &self.home, args)
    }
}

impl Drop for Ws {
    fn drop(&mut self) {
        if std::env::var_os("KEEP").is_some() {
            eprintln!("kept {}", self.root.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// A home with no workspace: plain tasks only.
pub fn plain_home() -> Ws {
    isolate();
    let root = temp_root("ts-plain");
    let home = root.join("home");
    Ws {
        e: Engine::new(&home),
        root: root.clone(),
        home,
        ws: root.join("none"),
    }
}

pub fn make_workspace(init: bool) -> Ws {
    isolate();
    let root = temp_root("ts-ws");
    let home = root.join("home");
    let ws = root.join("workspace");
    for (name, files) in REPOS {
        let origin = root.join("origins").join(format!("{name}.git"));
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        let dir = ws.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        for (f, s) in files {
            write(&dir.join(f), s);
        }
        commit_all(&dir, "init");
        git(&dir, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&dir, &["push", "-q", "-u", "origin", "main"]);
        write(&dir.join(".env.local"), format!("SECRET_{name}=1\n"));
    }
    write(
        &ws.join("web/node_modules/.marker"),
        "the workspace install\n",
    );
    let e = Engine::new(&home);
    if init {
        e.init(&ws, &InitOpts::default()).unwrap();
    }
    Ws { root, home, ws, e }
}

pub fn ts_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tl"))
}

pub fn cli(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(ts_bin())
        .args(args)
        .arg("--json")
        .current_dir(cwd)
        .env("TL_HOME", home)
        .env_remove("TL_TASK")
        .output()
        .unwrap()
}

pub fn ok_json(o: &Output) -> serde_json::Value {
    assert!(
        o.status.success(),
        "tl failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

/// Worktrees git knows about for a repo (excluding the repo itself).
pub fn worktrees(repo: &Path) -> Vec<String> {
    git(repo, &["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .skip(1)
        .map(String::from)
        .collect()
}
