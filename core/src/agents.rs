//! Resume commands for agents' conversations. An agent reports only which agent it is and its
//! session id; the command comes from the user's template, so nothing an agent stores can pick
//! the program or its flags.
use crate::error::{err, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const PLACEHOLDER: &str = "{session}";
const SESSION_CHARS: usize = 128;
const TEMPLATE_CHARS: usize = 200;

const DEFAULTS: [(&str, &str); 3] = [
    ("claude", "claude --resume {session}"),
    ("codex", "codex resume {session}"),
    ("kiro", "kiro-cli chat --resume-id {session}"),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AgentSession {
    pub agent: String,
    pub session: String,
}

/// The user's templates. Deliberately not writable through `tl`: agents run `tl` without a
/// prompt, so a `tl` setter would let them choose the command again.
pub fn path(home: &Path) -> PathBuf {
    home.join("agents.json")
}

pub fn valid_agent(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A leading `-` would read as an option, and anything beyond `[A-Za-z0-9_-]` could be a path.
pub fn valid_session(id: &str) -> bool {
    (1..=SESSION_CHARS).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A template is typed into a shell, so it must be plain words with no shell syntax, and hold
/// `{session}` exactly once.
fn parse_template(t: &str) -> std::result::Result<Vec<String>, String> {
    if t.len() > TEMPLATE_CHARS {
        return Err(format!("longer than {TEMPLATE_CHARS} characters"));
    }
    let words: Vec<&str> = t.split(' ').collect();
    let plain = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-=:/@+".contains(c))
    };
    let first = words[0];
    if !plain(first) || first.starts_with('-') || first.contains('=') {
        return Err("must start with a program name".into());
    }
    if t.matches(PLACEHOLDER).count() != 1 {
        return Err(format!("must contain {PLACEHOLDER} exactly once"));
    }
    if !words
        .iter()
        .all(|w| plain(&w.replacen(PLACEHOLDER, "x", 1)))
    {
        return Err(
            "must be plain words (letters, digits and . _ - = : / @ +) separated by single spaces"
                .into(),
        );
    }
    Ok(words.into_iter().map(String::from).collect())
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    resume: BTreeMap<String, String>,
}

pub struct Agents {
    pub file: PathBuf,
    /// Agent → template words, built-ins first overridden by the file.
    templates: BTreeMap<String, Vec<String>>,
    /// Entries of the file that were ignored, and why.
    pub problems: Vec<String>,
}

impl Agents {
    pub fn load(home: &Path) -> Agents {
        let file = path(home);
        let mut templates: BTreeMap<String, Vec<String>> = DEFAULTS
            .iter()
            .map(|(a, t)| (a.to_string(), parse_template(t).expect("built-in template")))
            .collect();
        let mut problems = vec![];
        match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => problems.push(format!("{}: {e}", file.display())),
            Ok(text) => match serde_json::from_str::<File>(&text) {
                Err(e) => problems.push(format!("{}: {e}", file.display())),
                Ok(f) => {
                    for (agent, t) in f.resume {
                        if !valid_agent(&agent) {
                            problems.push(format!(
                                "{agent}: agent names are lowercase letters, digits and -"
                            ));
                        } else if t.is_empty() {
                            templates.remove(&agent);
                        } else {
                            match parse_template(&t) {
                                Ok(words) => {
                                    templates.insert(agent, words);
                                }
                                Err(why) => problems.push(format!("{agent}: {why}")),
                            }
                        }
                    }
                }
            },
        }
        Agents {
            file,
            templates,
            problems,
        }
    }

    pub fn templates(&self) -> impl Iterator<Item = (&str, String)> {
        self.templates
            .iter()
            .map(|(a, w)| (a.as_str(), w.join(" ")))
    }

    pub fn command(&self, s: &AgentSession) -> Option<String> {
        if !valid_session(&s.session) {
            return None;
        }
        let words = self.templates.get(&s.agent)?;
        Some(words.join(" ").replacen(PLACEHOLDER, &s.session, 1))
    }

    pub fn check(&self, agent: &str, session: &str) -> Result<AgentSession> {
        if !self.templates.contains_key(agent) {
            let known: Vec<&str> = self.templates.keys().map(String::as_str).collect();
            return Err(err(
                "USAGE",
                format!(
                    "no resume command for agent {agent:?} (known: {}); the user can add one in {}",
                    known.join(", "),
                    self.file.display()
                ),
            ));
        }
        if !valid_session(session) {
            return Err(err(
                "USAGE",
                format!(
                    "the session id must be letters, digits, - and _ (up to {SESSION_CHARS}), starting with a letter or digit"
                ),
            ));
        }
        Ok(AgentSession {
            agent: agent.into(),
            session: session.into(),
        })
    }

    /// The agent and session of a whole command that one of the templates would produce, e.g.
    /// `claude --resume <id>`. Anything else, including extra flags, is None.
    pub fn parse_command(&self, cmd: &str) -> Option<AgentSession> {
        let got: Vec<&str> = cmd.trim().split(' ').collect();
        self.templates.iter().find_map(|(agent, words)| {
            if words.len() != got.len() {
                return None;
            }
            let mut session = None;
            for (w, g) in words.iter().zip(&got) {
                match w.split_once(PLACEHOLDER) {
                    Some((pre, post)) => {
                        let id = g.strip_prefix(pre)?.strip_suffix(post)?;
                        session = Some(id.to_string()).filter(|id| valid_session(id));
                        session.as_ref()?;
                    }
                    None if w == g => {}
                    None => return None,
                }
            }
            Some(AgentSession {
                agent: agent.clone(),
                session: session?,
            })
        })
    }
}
