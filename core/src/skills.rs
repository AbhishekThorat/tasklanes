//! Skills: instruction files any harness can follow, kept in `<home>/skills`. Each is a folder
//! with a `SKILL.md` (Agent Skills format: front matter with `name` and `description`) or a
//! single `.md` file. The app lists them; dragging one onto a terminal types a line pointing the
//! harness at the file.
use crate::error::Result;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

pub const BUILTIN_NAME: &str = "tasklanes";
const BUILTIN: &str = include_str!("../skills/tasklanes/SKILL.md");

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The file to read: `<dir>/SKILL.md` or the `.md` file itself.
    pub path: PathBuf,
    pub builtin: bool,
}

pub fn skills_dir(home: &Path) -> PathBuf {
    home.join("skills")
}

/// Writes the built-in skill, replacing an older copy. Leaves everything else alone.
pub fn ensure_builtin(home: &Path) -> Result<()> {
    // The pre-rename built-in, if it's still the stock copy.
    let old = skills_dir(home).join("task-switcher");
    if fs::read_to_string(old.join("SKILL.md"))
        .is_ok_and(|t| t.starts_with("---\nname: task-switcher\n"))
    {
        let _ = fs::remove_dir_all(&old);
    }
    let dir = skills_dir(home).join(BUILTIN_NAME);
    let file = dir.join("SKILL.md");
    if fs::read_to_string(&file).ok().as_deref() != Some(BUILTIN) {
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".SKILL.md.{}.tmp", std::process::id()));
        fs::write(&tmp, BUILTIN)?;
        fs::rename(&tmp, &file)?;
    }
    Ok(())
}

/// Skills in `<home>/skills`, the built-in one first, then by name.
pub fn list(home: &Path) -> Vec<Skill> {
    let Ok(rd) = fs::read_dir(skills_dir(home)) else {
        return vec![];
    };
    let mut out: Vec<Skill> = rd
        .filter_map(|e| e.ok())
        .filter(|e| {
            // Hidden entries, and names with control characters (a skill's path gets typed at a
            // prompt), are skipped.
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.') && !n.chars().any(char::is_control)
        })
        .filter_map(|e| {
            let p = e.path();
            let file = if p.is_dir() {
                p.join("SKILL.md")
            } else if p.extension().is_some_and(|x| x == "md") {
                p.clone()
            } else {
                return None;
            };
            let text = fs::read_to_string(&file).ok()?;
            let stem = if p.is_dir() {
                e.file_name()
            } else {
                p.file_stem()?.to_os_string()
            };
            let (name, description) = parse(&text, &stem.to_string_lossy());
            let builtin = p.is_dir() && e.file_name() == BUILTIN_NAME;
            Some(Skill {
                name,
                description,
                path: file,
                builtin,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.builtin
            .cmp(&a.builtin)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Name and description from YAML-ish front matter (`name:` / `description:` lines), else the
/// fallback name and the first text line (a heading's `#` dropped).
pub fn parse(text: &str, fallback: &str) -> (String, String) {
    let (mut name, mut desc) = (None, None);
    let mut body = text;
    if let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let v = v.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
                    match k.trim() {
                        "name" if !v.is_empty() => name = Some(v),
                        "description" if !v.is_empty() => desc = Some(v),
                        _ => {}
                    }
                }
            }
            body = rest[end + 4..].trim_start_matches(['-', '\r', '\n']);
        }
    }
    let desc = desc.unwrap_or_else(|| {
        body.lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("<!--"))
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .unwrap_or_default()
    });
    (name.unwrap_or_else(|| fallback.to_string()), desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_and_fallbacks() {
        assert_eq!(
            parse(
                "---\nname: pr\ndescription: \"Open a PR\"\n---\n# x\n",
                "dir"
            ),
            ("pr".into(), "Open a PR".into())
        );
        assert_eq!(
            parse("# Release checklist\n\nsteps", "release"),
            ("release".into(), "Release checklist".into())
        );
        assert_eq!(
            parse("---\nname: only\n---\n\nBody line\n", "d"),
            ("only".into(), "Body line".into())
        );
        assert_eq!(parse("", "empty"), ("empty".into(), String::new()));
    }

    #[test]
    fn control_characters_in_names_are_skipped() {
        let home = std::env::temp_dir().join(format!("ts-skills-{}", std::process::id()));
        let dir = skills_dir(&home);
        fs::create_dir_all(dir.join("ok")).unwrap();
        fs::write(dir.join("ok/SKILL.md"), "# fine").unwrap();
        fs::write(dir.join("evil\nrm -rf x.md"), "# bad").unwrap();
        let names: Vec<_> = list(&home).into_iter().map(|k| k.name).collect();
        let _ = fs::remove_dir_all(&home);
        assert_eq!(names, vec!["ok".to_string()]);
    }

    #[test]
    fn builtin_parses() {
        let (n, d) = parse(BUILTIN, "x");
        assert_eq!(n, BUILTIN_NAME);
        assert!(d.contains("tl add-repo"), "{d}");
    }
}
