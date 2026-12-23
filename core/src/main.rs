//! `tl` CLI. Output is JSON with --json, otherwise short human text. Exit 2 on a refusal
//! (with its code on stderr), 1 on anything else.
use std::path::PathBuf;
use tl_core::engine::{fmt_dur, now_ms, DoneOpts, Engine, InitOpts, Leftovers, NewTask, PatchMode};
use tl_core::error::{err, Result};
use tl_core::skills;

const USAGE: &str = "tl <command>
  workspace <folder> [--base <branch> | --base <repo>:<branch> ...]
                                              the folder holding your git clones (alias: init);
                                              again with the same folder: re-scan for new repos
  base <repo> <branch>                        change a repo's base branch
  new <title> [--desc text] [--repo r ...] [--folder dir] [--branch b]
                                              a task; terminals start in the workspace root
  info [task]                                 title, description, branch, time, summary,
                                              folders, repos
  summary [[task] \"<text>\" | -] [--agent <name> --session <id>] [--clear]
                                              the task's summary for the app: at most 5 lines
                                              (- reads stdin); with no text, prints it.
                                              --agent/--session: lets the app's \"Resume with
                                              agent\" button reopen this conversation, with the
                                              user's command for that agent (tl agents)
  agents                                      the resume command for each agent; the user
                                              edits them in ~/.tasklanes/agents.json
  add-repo [task] <repo> [--base b]           a worktree for the task; prints its path
                                              task: id, id prefix, branch; else $TL_TASK or cwd
                                              --base: cut from and compare with b, not the
                                              repo's base (again on an added repo: just set it)
  cwd [task] <folder> | --reset               start the task's terminals in a folder of yours
  remove-repo [task] <repo>                   only if no commits beyond base and clean
  list | status [task]
  patch [task] [--repo r] [--mode all|committed|uncommitted]
  check [task]                                what done would refuse over, changing nothing
  done [task] [--force] [--archive | --delete]
                                              refuses while anything is uncommitted or unpushed
                                              (--force saves it in git), and while a scratch
                                              folder has files outside git (archive or delete)
  cancel [task] --yes                         remove the task's worktrees, its local branches
                                              and its scratch folder, pushed or not
  history [--limit n] [--clear --yes]         finished tasks, newest first: title, outcome,
                                              time open and working, summary (kept on this
                                              Mac only, in ~/.tasklanes/history.jsonl)
  skills                                      skills in ~/.tasklanes/skills
  guard                                       a Claude Code PreToolUse hook: stops edits to the
                                              workspace's main clones (see README)";

struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, f: &str) -> bool {
        match self.0.iter().position(|a| a == f) {
            Some(i) => {
                self.0.remove(i);
                true
            }
            None => false,
        }
    }
    fn take(&mut self, f: &str) -> Result<Vec<String>> {
        let mut out = vec![];
        while let Some(i) = self.0.iter().position(|a| a == f) {
            if i + 1 >= self.0.len() {
                return Err(err("USAGE", format!("{f} needs a value")));
            }
            out.push(self.0.remove(i + 1));
            self.0.remove(i);
        }
        Ok(out)
    }
}

fn resolve(e: &Engine, r: Option<&str>) -> Result<String> {
    let env = std::env::var("TL_TASK").ok().filter(|s| !s.is_empty());
    let cwd = std::env::current_dir()?;
    match (r, env) {
        (Some(r), _) => e.resolve_task(Some(r), &cwd),
        // Inside a task's terminal: that task, unless cwd says otherwise (cd into another task).
        (None, Some(id)) => e
            .resolve_task(None, &cwd)
            .or_else(|_| e.resolve_task(Some(&id), &cwd)),
        (None, None) => e.resolve_task(None, &cwd),
    }
}

fn print<T: serde::Serialize>(json: bool, v: &T, human: String) -> Result<()> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(v).map_err(|e| err("IO", e.to_string()))?
        );
    } else if !human.is_empty() {
        println!("{human}");
    }
    Ok(())
}

fn run(argv: Vec<String>) -> Result<()> {
    let mut a = Args(argv);
    let json = a.flag("--json");
    let e = Engine::from_env();
    if a.0.is_empty() {
        println!("{USAGE}");
        return Ok(());
    }
    let cmd = a.0.remove(0);
    if matches!(cmd.as_str(), "info" | "list" | "status" | "check") {
        // A worktree an agent made itself on the task's branch counts as the task's.
        let _ = e.adopt_worktrees();
    }
    match cmd.as_str() {
        "init" | "workspace" => {
            let mut opts = InitOpts::default();
            for b in a.take("--base")? {
                match b.split_once(':') {
                    Some((repo, br)) => opts.base.insert(repo.into(), br.into()),
                    None => opts.base.insert("*".into(), b),
                };
            }
            let ws =
                a.0.first()
                    .ok_or_else(|| err("USAGE", format!("{cmd} <folder>")))?;
            let reg = e.init(&PathBuf::from(ws), &opts)?;
            let lines: Vec<String> = reg
                .repos
                .iter()
                .map(|r| format!("  {}  (base {})", r.name, r.base))
                .collect();
            print(
                json,
                &reg,
                format!(
                    "workspace {}\n{}",
                    reg.workspace.as_ref().unwrap().display(),
                    lines.join("\n")
                ),
            )
        }
        "base" => {
            let [repo, br] = a.0.as_slice() else {
                return Err(err("USAGE", "base <repo> <branch>"));
            };
            e.set_base(repo, br)?;
            print(
                json,
                &serde_json::json!({"ok": true}),
                format!("{repo}: base is now {br}"),
            )
        }
        "new" => {
            let repos = a.take("--repo")?;
            let branch = a.take("--branch")?.pop();
            let folder = a.take("--folder")?.pop().map(PathBuf::from);
            let description = a.take("--desc")?.pop();
            let t = e.new_task(&NewTask {
                title: a.0.join(" "),
                description,
                repos,
                branch,
                folder,
            })?;
            let repos: Vec<&str> = t.repos.iter().map(|r| r.repo.as_str()).collect();
            print(
                json,
                &t,
                format!(
                    "{}  {}  [{}]\n{}",
                    t.id,
                    t.branch,
                    repos.join(", "),
                    t.folder.display()
                ),
            )
        }
        "add-repo" | "remove-repo" => {
            let base = a.take("--base")?.pop();
            let repo =
                a.0.pop()
                    .ok_or_else(|| err("USAGE", format!("{cmd} [task] <repo>")))?;
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            if cmd == "add-repo" {
                let tr = e.add_repo_on(&id, &repo, base.as_deref())?;
                let shown = tr.folder.display().to_string();
                print(json, &tr, shown)
            } else {
                e.remove_repo(&id, &repo)?;
                print(
                    json,
                    &serde_json::json!({"ok": true}),
                    format!("removed {repo}"),
                )
            }
        }
        "info" => {
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let reg = e.load()?;
            let t = reg
                .tasks
                .iter()
                .find(|t| t.id == id)
                .ok_or_else(|| err("NO_TASK", id.clone()))?;
            let start = Engine::start_dir(&reg, t);
            let mut lines = vec![format!("task        {}", t.title)];
            if let Some(d) = &t.description {
                lines.push(format!("description {}", d.replace('\n', "\n            ")));
            }
            lines.push(format!("id          {}", t.id));
            lines.push(format!("branch      {}", t.branch));
            lines.push(format!(
                "time        {} open · {} working{}",
                fmt_dur(t.open_ms(now_ms())),
                fmt_dur(t.work_ms),
                if t.parked { " · parked" } else { "" }
            ));
            let mut notes = None;
            if let Some(ws) = &reg.workspace {
                lines.push(format!("workspace   {}", ws.display()));
                // The user's own notes on the workspace: which repo does what, how they connect.
                notes = ["AGENTS.md", "CLAUDE.md"]
                    .iter()
                    .map(|f| ws.join(f))
                    .find(|p| p.is_file());
                if let Some(n) = &notes {
                    lines.push(format!("notes       {}  (read it first)", n.display()));
                }
            }
            lines.push(format!("terminals   start in {}", start.display()));
            lines.push(format!("task folder {}", t.folder.display()));
            let avail: Vec<&str> = reg
                .repos
                .iter()
                .filter(|r| !t.repos.iter().any(|x| x.repo == r.name))
                .map(|r| r.name.as_str())
                .collect();
            if t.repos.is_empty() {
                lines.push("repos       none yet".into());
            }
            let status = e.status_cached(&id).unwrap_or_default();
            for r in &t.repos {
                let note = status
                    .iter()
                    .find(|s| s.repo == r.repo)
                    .map(stale_note)
                    .unwrap_or_default();
                lines.push(format!(
                    "repo        {}  {}{}",
                    r.repo,
                    r.folder.display(),
                    note
                ));
            }
            if !avail.is_empty() {
                lines.push(format!(
                    "can add     {}  (tl add-repo <repo>)",
                    avail.join(", ")
                ));
            }
            match &t.summary {
                Some(sm) => lines.push(format!(
                    "summary     {}\n            (as of {}; update it with tl summary)",
                    sm.replace('\n', "\n            "),
                    t.summary_at.as_deref().unwrap_or("?")
                )),
                None => lines.push("summary     none yet  (tl summary \"…\")".into()),
            }
            if let Some(cmd) = t
                .agent
                .as_ref()
                .and_then(|a| tl_core::agents::Agents::load(&e.home).command(a))
            {
                lines.push(format!("resume      {cmd}"));
            }
            let v = serde_json::json!({ "task": t, "workspace": reg.workspace, "notes": notes, "startDir": start, "available": avail, "repoStatus": status, "openMs": t.open_ms(now_ms()) });
            print(json, &v, lines.join("\n"))
        }
        "summary" => {
            // One argument is always the text (a short text could look like an id prefix);
            // with two, the first is the task. No text: print it.
            let clear = a.flag("--clear");
            let agent = a.take("--agent")?.pop();
            let session = a.take("--session")?.pop();
            let legacy = a.take("--resume")?.pop();
            let text = if clear { None } else { a.0.pop() };
            let text = match text.as_deref() {
                Some("-") => {
                    let mut s = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                    Some(s)
                }
                _ => text,
            };
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let mut t = if clear || text.is_some() {
                e.set_summary(&id, text.as_deref())?
            } else {
                e.get_task(&id)?
            };
            let agents = tl_core::agents::Agents::load(&e.home);
            // --resume is the 0.6 form: only a command a template produces is taken.
            let pair = match (agent, session, legacy) {
                (None, None, None) => None,
                (Some(a), Some(s), None) => Some((a, s)),
                (None, None, Some(cmd)) => {
                    let got = agents.parse_command(&cmd).ok_or_else(|| {
                        err(
                            "USAGE",
                            format!(
                                "--resume takes only the command tl agents lists for an agent; use --agent <name> --session <id> (not: {cmd})"
                            ),
                        )
                    })?;
                    Some((got.agent, got.session))
                }
                _ => return Err(err("USAGE", "give --agent and --session together")),
            };
            if let (Some((ag, se)), false) = (&pair, clear) {
                t = e.set_agent(&id, Some((ag, se)))?;
            }
            let resume = t.agent.as_ref().and_then(|a| agents.command(a));
            let changed = clear || text.is_some() || pair.is_some();
            let human = match (&t.summary, changed) {
                (_, true) if clear => "summary cleared".into(),
                (Some(sm), true) => {
                    format!("summary saved; it shows on the task in Tasklanes:\n{sm}")
                }
                (Some(sm), false) => sm.clone(),
                (None, _) => "no summary yet".into(),
            };
            print(
                json,
                &serde_json::json!({ "summary": t.summary, "summaryAt": t.summary_at, "agent": t.agent, "resume": resume }),
                human,
            )
        }
        "cwd" => {
            let reset = a.flag("--reset");
            let dir = if reset {
                None
            } else {
                Some(PathBuf::from(a.0.pop().ok_or_else(|| {
                    err("USAGE", "cwd [task] <folder> | --reset")
                })?))
            };
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let t = e.set_task_cwd(&id, dir.as_deref())?;
            let reg = e.load()?;
            let human = format!(
                "new terminals start in {}",
                Engine::start_dir(&reg, &t).display()
            );
            print(json, &t, human)
        }
        "cancel" => {
            let yes = a.flag("--yes");
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            if !yes {
                let c = e.done_check(&id)?;
                let t = e.get_task(&id)?;
                let mut lines = vec![format!("cancel \"{}\" would delete:", t.title)];
                for r in &t.repos {
                    lines.push(format!(
                        "  {}: worktree {} and local branch {}",
                        r.repo,
                        r.folder.display(),
                        t.branch
                    ));
                }
                for r in &c.risks {
                    lines.push(format!("  LOST: {}: {}", r.repo, r.why));
                }
                if t.owned {
                    lines.push(format!(
                        "  the task folder {}{}",
                        t.folder.display(),
                        if c.leftovers.is_empty() {
                            String::new()
                        } else {
                            format!(" with {}", c.leftovers.join(", "))
                        }
                    ));
                }
                lines.push("Run again with --yes to do it.".into());
                return Err(err("CONFIRM", lines.join("\n")));
            }
            let r = e.cancel(&id)?;
            let mut lines: Vec<String> = r
                .repos
                .iter()
                .map(|x| format!("{x}: worktree removed"))
                .collect();
            lines.extend(
                r.branches_deleted
                    .iter()
                    .map(|b| format!("deleted branch {b}")),
            );
            lines.push(if r.folder_removed {
                format!("removed {}", r.folder.display())
            } else {
                format!("your folder stays: {}", r.folder.display())
            });
            print(json, &r, lines.join("\n"))
        }
        "skills" => {
            let _ = skills::ensure_builtin(&e.home);
            let list = skills::list(&e.home);
            let lines: Vec<String> = list
                .iter()
                .map(|s| format!("{}  {}\n    {}", s.name, s.path.display(), s.description))
                .collect();
            print(
                json,
                &list,
                format!(
                    "{}\n(folder: {})",
                    lines.join("\n"),
                    skills::skills_dir(&e.home).display()
                ),
            )
        }
        "agents" => {
            let agents = tl_core::agents::Agents::load(&e.home);
            let templates: std::collections::BTreeMap<&str, String> = agents.templates().collect();
            let mut human: Vec<String> = templates
                .iter()
                .map(|(a, t)| format!("{a:<10}{t}"))
                .collect();
            human.extend(agents.problems.iter().map(|p| format!("ignored   {p}")));
            human.push(format!(
                "(edit {} to add or change one: {{\"resume\": {{\"<agent>\": \"<command with {{session}}>\"}}}})",
                agents.file.display()
            ));
            print(
                json,
                &serde_json::json!({ "file": agents.file, "resume": templates, "problems": agents.problems }),
                human.join("\n"),
            )
        }
        "history" => {
            if a.flag("--clear") {
                if !a.flag("--yes") {
                    return Err(err(
                        "CONFIRM",
                        format!(
                            "this deletes the record of every finished task ({}); add --yes",
                            e.history_path().display()
                        ),
                    ));
                }
                e.clear_history()?;
                return print(
                    json,
                    &serde_json::json!({ "cleared": true }),
                    "history cleared".into(),
                );
            }
            let limit = match a.take("--limit")?.pop() {
                Some(n) => n
                    .parse::<usize>()
                    .map_err(|_| err("USAGE", "--limit takes a number"))?,
                None => usize::MAX,
            };
            let mut list = e.history()?;
            list.truncate(limit);
            let lines: Vec<String> = list
                .iter()
                .map(|h| {
                    // "2026-12-11T14:03:22.120Z" → "2026-12-11 14:03" (UTC)
                    let when = h
                        .ended_at
                        .get(..16)
                        .unwrap_or(&h.ended_at)
                        .replace('T', " ");
                    let mut s = format!(
                        "{when}  {:<9}  {}\n    {} open · {} working",
                        h.outcome,
                        h.title,
                        fmt_dur(h.open_ms),
                        fmt_dur(h.work_ms)
                    );
                    if !h.repos.is_empty() {
                        s += &format!(" · {}", h.repos.join(", "));
                    }
                    if let Some(sum) = &h.summary {
                        for l in sum.lines() {
                            s += &format!("\n    {l}");
                        }
                    }
                    s
                })
                .collect();
            let human = if lines.is_empty() {
                "no finished tasks yet (Done and Cancel add them here)".into()
            } else {
                lines.join("\n")
            };
            print(json, &list, human)
        }
        "list" => {
            let reg = e.load()?;
            let lines: Vec<String> = reg
                .tasks
                .iter()
                .map(|t| {
                    let repos: Vec<&str> = t.repos.iter().map(|r| r.repo.as_str()).collect();
                    let kind = if t.owned { "scratch" } else { "folder" };
                    format!(
                        "{}  {kind:7}  [{}]  {}  ({})",
                        &t.id[..8],
                        repos.join(", "),
                        t.title,
                        t.folder.display()
                    )
                })
                .collect();
            print(json, &reg.tasks, lines.join("\n"))
        }
        "status" => {
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let st = e.status(&id)?;
            let lines: Vec<String> = st
                .iter()
                .map(|s| {
                    format!(
                        "{}: {} +{}/-{} vs {}  {} uncommitted  {} unpushed  \"{}\"{}",
                        s.repo,
                        s.branch,
                        s.ahead,
                        s.behind,
                        s.base,
                        s.dirty.len(),
                        s.unpushed,
                        s.last_commit,
                        stale_note(s)
                    )
                })
                .collect();
            let human = if lines.is_empty() {
                "no repos in this task".to_string()
            } else {
                lines.join("\n")
            };
            print(json, &st, human)
        }
        "patch" => {
            let repo = a.take("--repo")?.pop();
            let mode: PatchMode = a
                .take("--mode")?
                .pop()
                .unwrap_or_else(|| "all".into())
                .parse()?;
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let ps = e.patch(&id, mode, repo.as_deref())?;
            let text: Vec<String> = ps
                .iter()
                .map(|p| format!("# repo: {}\n{}", p.repo, p.patch))
                .collect();
            print(json, &ps, text.join("\n"))
        }
        "check" => {
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let c = e.done_check(&id)?;
            let mut lines: Vec<String> = c
                .risks
                .iter()
                .map(|r| format!("{}: {}", r.repo, r.why))
                .collect();
            if !c.leftovers.is_empty() {
                lines.push(format!(
                    "outside git in the task folder: {}",
                    c.leftovers.join(", ")
                ));
            }
            if lines.is_empty() {
                lines.push("nothing to lose: done will go ahead".into());
            }
            print(json, &c, lines.join("\n"))
        }
        "done" => {
            let force = a.flag("--force");
            let (arch, del) = (a.flag("--archive"), a.flag("--delete"));
            if arch && del {
                return Err(err("USAGE", "pick one of --archive or --delete"));
            }
            let leftovers = if arch {
                Some(Leftovers::Archive)
            } else if del {
                Some(Leftovers::Delete)
            } else {
                None
            };
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let r = e.done(&id, DoneOpts { force, leftovers })?;
            let mut lines: Vec<String> = r
                .repos
                .iter()
                .map(|x| {
                    let mut l = format!("{}: worktree removed, branch {}", x.repo, x.branch);
                    if let Some(why) = &x.reason {
                        l += &format!(" ({why})");
                    }
                    if let Some(s) = &x.safety_ref {
                        l += &format!("; uncommitted work at {s}");
                    }
                    if let Some(p) = &x.archived {
                        l += &format!("; kept files copied to {}", p.display());
                    }
                    l
                })
                .collect();
            if let Some(p) = &r.archived {
                lines.push(format!("files in the task folder moved to {}", p.display()));
            }
            if !r.deleted.is_empty() {
                lines.push(format!("deleted: {}", r.deleted.join(", ")));
            }
            lines.push(if r.folder_removed {
                format!("removed {}", r.folder.display())
            } else {
                format!("your folder stays: {}", r.folder.display())
            });
            print(json, &r, lines.join("\n"))
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(err("USAGE", format!("unknown command: {other}\n{USAGE}"))),
    }
}

/// `tl guard`: a Claude Code PreToolUse hook for Edit, Write, MultiEdit and NotebookEdit. Reads
/// the hook's JSON on stdin; when the file is in a workspace repo's main clone, answers "deny"
/// inside a task's terminal ($TL_TASK: the agent should use its worktree) and "ask" anywhere
/// else (the user decides). Prints nothing, and lets the edit through, in every other case,
/// including bad input: a broken guard must never block work.
fn guard() {
    use std::io::Read;
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&input) else {
        return;
    };
    let ti = &v["tool_input"];
    let Some(file) = ti["file_path"].as_str().or(ti["notebook_path"].as_str()) else {
        return;
    };
    let mut path = PathBuf::from(file);
    if path.is_relative() {
        match v["cwd"].as_str() {
            Some(cwd) => path = PathBuf::from(cwd).join(path),
            None => return,
        }
    }
    let Some(repo) = Engine::from_env().main_clone_of(&path) else {
        return;
    };
    let in_task = std::env::var("TL_TASK").is_ok_and(|t| !t.is_empty());
    let (decision, reason) = if in_task {
        ("deny", format!(
            "{} is in the main clone of {repo}, which every task shares. Work in this task's worktree instead: cd \"$(tl add-repo {repo})\" and make the change there.",
            path.display()
        ))
    } else {
        ("ask", format!(
            "{} is in the main clone of {repo}, which Tasklanes tasks share. Task work belongs in a worktree (tl add-repo {repo}). Edit the main clone anyway?",
            path.display()
        ))
    };
    let out = serde_json::json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": decision,
        "permissionDecisionReason": reason,
    }});
    println!("{out}");
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("guard") {
        return guard();
    }
    if let Err(e) = run(argv) {
        eprintln!("tl: {}: {}", e.code, e.message);
        std::process::exit(if e.code == "IO" || e.code == "PANIC" {
            1
        } else {
            2
        });
    }
}

/// Said only when the base couldn't be refreshed, so an agent doesn't trust a stale diff.
fn stale_note(s: &tl_core::engine::RepoStatus) -> String {
    match &s.fetch_error {
        Some(why) => format!(
            "  [base origin/{} is from {}; couldn't update: {why}]",
            s.base,
            s.base_date.as_deref().unwrap_or("an unknown date")
        ),
        None => String::new(),
    }
}
