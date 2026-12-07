//! Dependency state of a worktree: not installed, installed, or the lockfile changed since.
use serde::Serialize;
use std::path::Path;
use std::time::SystemTime;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DepsInfo {
    pub cmd: &'static str,
    /// none | installed | stale
    pub state: &'static str,
}

const DEPS: [(&str, &str, &[&str]); 4] = [
    (
        "yarn.lock",
        "yarn install",
        &[
            "node_modules/.yarn-state.yml",
            "node_modules/.yarn-integrity",
            "node_modules",
        ],
    ),
    (
        "pnpm-lock.yaml",
        "pnpm install",
        &["node_modules/.modules.yaml", "node_modules"],
    ),
    (
        "package-lock.json",
        "npm install",
        &["node_modules/.package-lock.json", "node_modules"],
    ),
    ("mix.lock", "mix deps.get", &["deps"]),
];

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

pub fn deps_info(folder: &Path) -> Option<DepsInfo> {
    for (lock, cmd, markers) in DEPS {
        let Some(lock_at) = mtime(&folder.join(lock)) else {
            continue;
        };
        for m in markers {
            if let Some(at) = mtime(&folder.join(m)) {
                return Some(DepsInfo {
                    cmd,
                    state: if lock_at > at { "stale" } else { "installed" },
                });
            }
        }
        return Some(DepsInfo { cmd, state: "none" });
    }
    None
}
