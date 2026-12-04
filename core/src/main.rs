//! `ts` CLI. Output is JSON with --json, otherwise short human text. Exit 2 on a refusal
//! (with its code on stderr), 1 on anything else.
use std::path::PathBuf;
use ts_core::engine::{DoneOpts, Engine, InitOpts, Leftovers, NewTask, PatchMode};
use ts_core::error::{err, Result};

const USAGE: &str = "ts <command>
  init <workspace> [--base <branch> | --base <repo>:<branch> ...]   attach your repos (optional)
  base <repo> <branch>                        change a repo's base branch
  new <title> [--repo r ...] [--folder dir] [--branch b]
                                              a task: a scratch folder, or --folder to work in an
                                              existing one; repos optional
  add-repo [task] <repo>                      task: id, id prefix, branch; else $TS_TASK or cwd
  remove-repo [task] <repo>                   only if no commits beyond base and clean
  list | status [task]
  patch [task] [--repo r] [--mode all|committed|uncommitted]
  check [task]                                what done would refuse over, changing nothing
  done [task] [--force] [--archive | --delete]
                                              refuses while anything is uncommitted or unpushed
                                              (--force saves it in git), and while a scratch
                                              folder has files outside git (archive or delete)";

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
    let env = std::env::var("TS_TASK").ok().filter(|s| !s.is_empty());
    let cwd = std::env::current_dir()?;
    match (r, env) {
        (Some(r), _) => e.resolve_task(Some(r), &cwd),
        // Inside a task's terminal: that task, unless cwd says otherwise (cd into another task).
        (None, Some(id)) => e.resolve_task(None, &cwd).or_else(|_| e.resolve_task(Some(&id), &cwd)),
        (None, None) => e.resolve_task(None, &cwd),
    }
}

fn print<T: serde::Serialize>(json: bool, v: &T, human: String) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(v).map_err(|e| err("IO", e.to_string()))?);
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
    match cmd.as_str() {
        "init" => {
            let mut opts = InitOpts::default();
            for b in a.take("--base")? {
                match b.split_once(':') {
                    Some((repo, br)) => opts.base.insert(repo.into(), br.into()),
                    None => opts.base.insert("*".into(), b),
                };
            }
            let ws = a.0.first().ok_or_else(|| err("USAGE", "init <workspace>"))?;
            let reg = e.init(&PathBuf::from(ws), &opts)?;
            let lines: Vec<String> = reg.repos.iter().map(|r| format!("  {}  (base {})", r.name, r.base)).collect();
            print(json, &reg, format!("workspace {}\n{}", reg.workspace.as_ref().unwrap().display(), lines.join("\n")))
        }
        "base" => {
            let [repo, br] = a.0.as_slice() else { return Err(err("USAGE", "base <repo> <branch>")) };
            e.set_base(repo, br)?;
            print(json, &serde_json::json!({"ok": true}), format!("{repo}: base is now {br}"))
        }
        "new" => {
            let repos = a.take("--repo")?;
            let branch = a.take("--branch")?.pop();
            let folder = a.take("--folder")?.pop().map(PathBuf::from);
            let t = e.new_task(&NewTask { title: a.0.join(" "), repos, branch, folder })?;
            let repos: Vec<&str> = t.repos.iter().map(|r| r.repo.as_str()).collect();
            print(json, &t, format!("{}  {}  [{}]\n{}", t.id, t.branch, repos.join(", "), t.folder.display()))
        }
        "add-repo" | "remove-repo" => {
            let repo = a.0.pop().ok_or_else(|| err("USAGE", format!("{cmd} [task] <repo>")))?;
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            if cmd == "add-repo" {
                let tr = e.add_repo(&id, &repo)?;
                let shown = tr.folder.display().to_string();
                print(json, &tr, shown)
            } else {
                e.remove_repo(&id, &repo)?;
                print(json, &serde_json::json!({"ok": true}), format!("removed {repo}"))
            }
        }
        "list" => {
            let reg = e.load()?;
            let lines: Vec<String> = reg
                .tasks
                .iter()
                .map(|t| {
                    let repos: Vec<&str> = t.repos.iter().map(|r| r.repo.as_str()).collect();
                    let kind = if t.owned { "scratch" } else { "folder" };
                    format!("{}  {kind:7}  [{}]  {}  ({})", &t.id[..8], repos.join(", "), t.title, t.folder.display())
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
                        "{}: {} +{}/-{}  {} uncommitted  {} unpushed  \"{}\"",
                        s.repo,
                        s.branch,
                        s.ahead,
                        s.behind,
                        s.dirty.len(),
                        s.unpushed,
                        s.last_commit
                    )
                })
                .collect();
            let human = if lines.is_empty() { "no repos in this task".to_string() } else { lines.join("\n") };
            print(json, &st, human)
        }
        "patch" => {
            let repo = a.take("--repo")?.pop();
            let mode: PatchMode = a.take("--mode")?.pop().unwrap_or_else(|| "all".into()).parse()?;
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let ps = e.patch(&id, mode, repo.as_deref())?;
            let text: Vec<String> = ps.iter().map(|p| format!("# repo: {}\n{}", p.repo, p.patch)).collect();
            print(json, &ps, text.join("\n"))
        }
        "check" => {
            let id = resolve(&e, a.0.first().map(String::as_str))?;
            let c = e.done_check(&id)?;
            let mut lines: Vec<String> = c.risks.iter().map(|r| format!("{}: {}", r.repo, r.why)).collect();
            if !c.leftovers.is_empty() {
                lines.push(format!("outside git in the task folder: {}", c.leftovers.join(", ")));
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
            let leftovers = if arch { Some(Leftovers::Archive) } else if del { Some(Leftovers::Delete) } else { None };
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

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(argv) {
        eprintln!("ts: {}: {}", e.code, e.message);
        std::process::exit(if e.code == "IO" || e.code == "PANIC" { 1 } else { 2 });
    }
}
