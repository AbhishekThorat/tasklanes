//! Thin, safe wrappers over the `git` binary.
use crate::error::{err, Result};
use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

/// Variables that would silently point git at another repo, index or tree than `cwd`'s.
const GIT_SCOPE_VARS: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
];

fn run<I, S>(cwd: &Path, args: I, env: &[(&str, &OsStr)], raw: bool) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<std::ffi::OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(cwd).args(&args).stdin(Stdio::null());
    for k in GIT_SCOPE_VARS {
        cmd.env_remove(k);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd
        .output()
        .map_err(|e| err("GIT", format!("cannot run git: {e}")))?;
    if !out.status.success() {
        let shown: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        return Err(err(
            "GIT",
            format!(
                "git {} (in {}): {}",
                shown.join(" "),
                cwd.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(if raw { s } else { s.trim_end().to_string() })
}

/// Output with trailing whitespace trimmed.
pub fn git<I, S>(cwd: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run(cwd, args, &[], false)
}

/// Output exactly as git printed it (patches, -z lists).
pub fn git_raw<I, S>(cwd: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run(cwd, args, &[], true)
}

pub fn git_ok<I, S>(cwd: &Path, args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run(cwd, args, &[], false).is_ok()
}

pub fn ref_exists(cwd: &Path, r: &str) -> bool {
    git_ok(cwd, ["rev-parse", "--verify", "-q", r])
}

pub fn validate_branch(name: &str) -> Result<()> {
    let bad = || err("BAD_BRANCH", format!("invalid branch name: {name}"));
    if name.is_empty() || name.starts_with('-') {
        return Err(bad());
    }
    let ok = Command::new("git")
        .args(["check-ref-format", "--branch", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(bad())
    }
}

/// Tree of the folder's full working state (tracked + untracked, minus ignored), built on a
/// throwaway index so neither HEAD nor the real index is touched. Used for patches and for
/// saving uncommitted work under refs/tasks/* before a forced removal.
pub fn snapshot_tree(dir: &Path) -> Result<String> {
    let tmp = std::env::temp_dir().join(format!("ts-idx-{}", uuid::Uuid::new_v4()));
    let res = (|| {
        let real = git(
            dir,
            ["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )?;
        let _ = std::fs::copy(&real, &tmp);
        let env = [("GIT_INDEX_FILE", tmp.as_os_str())];
        run(dir, ["add", "-A", "--", "."], &env, false)?;
        run(dir, ["write-tree"], &env, false)
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}

/// The base branch a repo's tasks start from: the remote's default branch if known, else main
/// or master, else whatever is checked out.
pub fn detect_base(dir: &Path) -> String {
    if let Ok(h) = git(
        dir,
        ["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"],
    ) {
        if let Some(b) = h.strip_prefix("origin/") {
            return b.to_string();
        }
    }
    for b in ["main", "master"] {
        if ref_exists(dir, &format!("refs/heads/{b}")) {
            return b.to_string();
        }
    }
    git(dir, ["symbolic-ref", "-q", "--short", "HEAD"])
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".into())
}
