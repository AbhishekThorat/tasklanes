// Tasklanes site: the running lanes in the hero, and a working model of the app.
'use strict';
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;

/* ---------- Hero: four lanes, each a task streaming its own work ---------- */
const P = (dir) => `<span class="p">${dir} ❯</span> `;
const LANES = [
  [
    { t: `${P('fix-sso')}claude`, st: ['busy', 'claude, working'] },
    { t: '● Reading web/src/auth/callback.ts and api/lib/saml.ex' },
    { t: '● The relay state is checked after the assertion is parsed' },
    { t: '<span class="g">✓</span> Edited api/lib/saml.ex (+14 −3)' },
    { t: '● Running mix test test/saml_test.exs' },
    { t: '<span class="g">✓</span> 31 tests, 0 failures' },
    { t: '● Committed "Check relay state before parsing" in api' },
    { t: `${P('fix-sso')}git push -u origin task/fix-sso-3f9a2c`, st: ['idle', 'zsh, idle'] },
    { t: '<span class="d">To github.com:acme/api.git  * [new branch]</span>', st: ['busy', 'claude, working'] },
  ],
  [
    { t: `${P('bulk-export')}kiro-cli chat`, st: ['busy', 'kiro-cli, working'] },
    { t: '> Stream audit logs as CSV, 10k rows per chunk' },
    { t: 'Planning: 3 files in api/lib/export/' },
    { t: '<span class="y">? Allow running: mix test test/export_test.exs (y/n)</span>', st: ['input', 'kiro-cli, needs input'] },
    { t: '> y', st: ['busy', 'kiro-cli, working'] },
    { t: '<span class="g">✓</span> 12 tests, 0 failures' },
    { t: 'Wrote api/lib/export/csv_stream.ex' },
    { t: '<span class="y">? Commit these changes? (y/n)</span>', st: ['input', 'kiro-cli, needs input'] },
  ],
  [
    { t: `${P('web')}codex "move the build to Node 24"`, st: ['busy', 'codex, working'] },
    { t: 'Updated .nvmrc, package.json engines, CI matrix' },
    { t: 'Running yarn install' },
    { t: '<span class="d">➤ YN0000: Done in 38s 214ms</span>' },
    { t: 'Running yarn build' },
    { t: '<span class="g">✓</span> built in 41.2s' },
    { t: 'Running yarn test --run' },
    { t: '<span class="g">✓</span> 412 passed (6.8s)' },
  ],
  [
    { t: `${P('notes')}ls`, st: ['idle', 'zsh, idle'] },
    { t: 'timeline.md  actions.md  root-cause.md' },
    { t: `${P('notes')}grep -c "^- " actions.md` },
    { t: '9' },
    { t: `${P('notes')}vim root-cause.md`, st: ['busy', 'vim, working'] },
    { t: '<span class="d">"root-cause.md" 48L, 2961B written</span>', st: ['idle', 'zsh, idle'] },
  ],
];
function runLanes() {
  const lanes = [...document.querySelectorAll('.lane')];
  const state = lanes.map(() => ({ i: 0, lines: [] }));
  const paint = (k) => {
    const el = lanes[k], s = state[k], step = LANES[k][s.i % LANES[k].length];
    s.lines.push(step.t); s.lines = s.lines.slice(-3);
    el.querySelector('pre').innerHTML = `<div>${s.lines.join('\n')}</div>`;
    if (step.st) {
      el.querySelector('.st .dot').className = `dot ${step.st[0]}`;
      el.querySelector('.st span').textContent = step.st[1];
    }
    s.i++;
  };
  if (reduced) { // a still picture: each lane part-way through its work
    lanes.forEach((_, k) => { for (let n = 0; n < 4; n++) paint(k); });
    return;
  }
  lanes.forEach((_, k) => paint(k));
  let visible = true;
  new IntersectionObserver((es) => { visible = es[0].isIntersecting; }).observe($('lanes'));
  const tick = (k) => setTimeout(() => { if (visible && !document.hidden) paint(k); tick(k); }, 1300 + Math.random() * 1700);
  lanes.forEach((_, k) => setTimeout(() => tick(k), k * 420));
}
runLanes();

/* ---------- Demo: a model of the app with simulated git and agents ---------- */
const WS = '~/code';
// The workspace's AGENTS.md: the user's notes on which repo does what (tl info points to it).
const NOTES = ['# Workspace', '- web: the customer app (React). Talks to api.', '- api: the backend (Elixir). Owns auth and exports.', '- infra: Terraform. Change only with a reviewer.'];
const ALL_REPOS = ['web', 'api', 'infra'];
const DIFFS = {
  'src/auth/callback.ts': ['@@ -18,9 +18,14 @@ export async function samlCallback(req: Request) {', ' const form = await req.formData();', '-const assertion = parseAssertion(form.get("SAMLResponse"));', '-const relay = form.get("RelayState");', '+const relay = form.get("RelayState");', '+if (!isKnownRelay(relay)) {', '+  return redirect("/login?error=relay");', '+}', '+const assertion = parseAssertion(form.get("SAMLResponse"));', ' const session = await startSession(assertion);'],
  'src/auth/relay.ts': ['@@ -0,0 +1,6 @@', '+const ALLOWED = new Set(["/app", "/settings", "/billing"]);', '+', '+export function isKnownRelay(r: unknown): r is string {', '+  return typeof r === "string" && ALLOWED.has(r);', '+}'],
  'lib/saml.ex': ['@@ -40,7 +40,9 @@ defmodule Api.Saml do', '   def verify(conn, params) do', '-    with {:ok, a} <- parse(params["SAMLResponse"]) do', '+    with :ok <- check_relay(params["RelayState"]),', '+         {:ok, a} <- parse(params["SAMLResponse"]) do', '       {:ok, a}'],
  'lib/export/csv_stream.ex': ['@@ -0,0 +1,8 @@', '+defmodule Api.Export.CsvStream do', '+  @chunk 10_000', '+', '+  def stream(query) do', '+    Repo.stream(query, max_rows: @chunk)', '+    |> CSV.encode(headers: true)', '+  end', '+end'],
};
const diffFor = (f) => DIFFS[f] || ['@@ -1,3 +1,4 @@', ' // ' + f, '+// changed in this task', ' export {};'];

let S, seq = 0;
const uid = () => ++seq;
function fresh() {
  seq = 0;
  const t1 = {
    id: uid(), title: 'Fix SSO callback 500', desc: 'The SAML callback returns 500 when RelayState is missing. Since Tuesday.', open: '1h 40m', work: '52m',
    sum: 'Fixing the SAML callback 500 when RelayState is missing (web).\nDone: root cause, guard in callback.ts, regression test.\nPending: relay.ts cleanup, push and PR.',
    slug: 'fix-sso-3f9a2c', owned: true, resume: 'claude --resume 3f9a2c71-5b0e-4d8a-9c64-1e07b2a8d5f3',
    repos: { web: { commits: [{ msg: 'Check relay state before parsing', files: ['src/auth/callback.ts'], pushed: false }], dirty: ['src/auth/relay.ts'] } },
    terms: [], tab: null,
  };
  const t2 = {
    id: uid(), title: 'Bulk export for audit logs', desc: 'Stream audit logs as CSV for the compliance team.', slug: 'bulk-export-91c0de', owned: true, resume: 'claude --resume 91c0de42-77a1-4c3b-8f10-6d2e5a9b0c18', open: '3h 05m', work: '1h 12m',
    sum: 'CSV export of audit logs, streamed 10k rows at a time (api).\nDone: stream and tests, committed.\nWaiting on you: OK to push the branch?',
    repos: { api: { commits: [{ msg: 'Add CSV stream for audit logs', files: ['lib/export/csv_stream.ex'], pushed: true }], dirty: [] } },
    terms: [], tab: null,
  };
  const t3 = { id: uid(), title: 'Review the Q3 incident notes', desc: '', slug: 'q3-notes-c41a07', owned: true, open: '25m', work: '0s', sum: '', repos: {}, terms: [], tab: null };
  S = { tasks: [t1, t2, t3], sel: t1.id, tries: new Set(), hist: [] };
  const a = term(t1, `${WS}/.tasks/${t1.slug}/web`);
  a.lines.push(`<span class="p">web ❯</span> git log --oneline -1`, `<span class="d">e81c2f0</span> Check relay state before parsing`);
  const b = term(t2, `${WS}/.tasks/${t2.slug}/api`, 'kiro-cli', 'input');
  b.lines.push(`<span class="p">api ❯</span> kiro-cli chat`, '> Stream audit logs as CSV, 10k rows per chunk', '<span class="g">✓</span> Wrote lib/export/csv_stream.ex and committed it', '<span class="y">? Push the branch now? (y/n)</span>');
  b.agent = { kind: 'ask-push' };
  term(t3, WS);
}
function term(t, cwd, label = 'zsh', status = 'idle') {
  const x = { id: uid(), n: t.terms.length + 1, cwd, label, status, lines: [], agent: null, input: '' };
  t.terms.push(x); t.tab = x.id; return x;
}
const cur = () => S.tasks.find((t) => t.id === S.sel);
const branch = (t) => `task/${t.slug}`;
const unpushed = (r) => r.commits.filter((c) => !c.pushed).length;
const taskStatus = (t) => {
  const x = t.terms.find((y) => y.status === 'input') || t.terms.find((y) => y.status === 'busy') || t.terms[0];
  if (t.parked) return { dot: '', text: 'parked' };
  return x ? { dot: x.status, text: x.label + (x.status === 'busy' ? ', working' : x.status === 'input' ? ', needs input' : ', idle') } : { dot: '', text: 'no terminals' };
};
const short = (p) => p.replace(`${WS}/.tasks/`, '…/');
const dirName = (p) => p === WS ? 'code' : p.split('/').pop();
function tried(k) {
  if (S.tries.has(k)) return;
  S.tries.add(k);
  const li = document.querySelector(`#tries li[data-k="${k}"]`); if (li) li.classList.add('done');
}

/* Rendering */
function render() {
  const t = cur();
  const card = (x) => {
    const st = taskStatus(x), n = Object.keys(x.repos).length;
    return `<button class="card${x.id === S.sel ? ' sel' : ''}${x.parked ? ' parked' : ''}" data-sel="${x.id}"><span class="t"><i class="dot ${st.dot}"></i><span>${esc(x.title)}</span></span><span class="m">${esc(st.text)}${n ? `, ${n} repo${n > 1 ? 's' : ''}` : ''}, ${esc(x.open)}</span></button>`;
  };
  const parked = S.tasks.filter((x) => x.parked);
  if (!moving?.on) $('dTasks').innerHTML = (S.tasks.filter((x) => !x.parked).map(card).join('')
    + (parked.length ? `<div class="grp">Parked <span class="small">${parked.length}</span></div>${parked.map(card).join('')}` : ''))
    || '<p class="small pad">No tasks. Create one with New task.</p>';
  $('dSkills').innerHTML = SKILLS.map((k, i) => `<button class="skill" draggable="true" data-skill="${i}" title="Drag onto a terminal, or click to type it"><b>${esc(k.name)}</b><span>${esc(k.desc)}</span></button>`).join('');
  if (!t) {
    $('dHead').innerHTML = ''; $('dTabs').innerHTML = ''; $('dRepos').innerHTML = '';
    $('dBody').innerHTML = '<div class="empty"><p>Create a task: a title and, if you like, a description.</p><p><button class="pri" data-a="new">New task</button></p></div>';
    return;
  }
  $('dHead').innerHTML = `<div class="title">${esc(t.title)}</div>${t.desc ? `<div class="sub">${esc(t.desc)}</div>` : ''}<div class="sub">Branch ${branch(t)}. Terminals start in the workspace root, ${WS}.</div>
    <div class="acts">${t.parked ? '<button class="pri" data-a="resume">Resume</button>' : '<button data-a="park" title="Set it aside: closes its terminals; worktrees and work stay">Park</button><button data-a="term">New terminal</button>'}<button data-a="done">Done</button><button class="danger" data-a="cancel">Cancel task</button></div>`;
  const nChg = Object.values(t.repos).reduce((a, r) => a + r.dirty.length + r.commits.flatMap((c) => c.files).length, 0);
  $('dTabs').innerHTML = t.terms.map((x) => `<button class="tab${t.tab === x.id ? ' on' : ''}" role="tab" aria-selected="${t.tab === x.id}" data-tab="${x.id}"><i class="dot sm ${x.status}"></i> ${esc(x.label)} ${x.n}</button>`).join('')
    + `<button class="tab${t.tab === 'chg' ? ' on' : ''}" role="tab" aria-selected="${t.tab === 'chg'}" data-tab="chg">± Changes${nChg ? ` (${nChg})` : ''}</button>`;
  renderBody(t);
  renderRepos(t);
}
function renderBody(t) {
  if (t.tab === 'chg') return renderChanges(t);
  const x = t.terms.find((y) => y.id === t.tab);
  if (!x && t.parked) { $('dBody').innerHTML = `<div class="empty"><p><b>Parked.</b> Its terminals are closed; worktrees, branches and uncommitted work are as you left them.</p><p>Resume opens a terminal again, and <code>claude --continue</code> picks up the conversation.</p><p><button class="pri" data-a="resume">Resume</button></p></div>`; return; }
  if (!x) { $('dBody').innerHTML = '<div class="empty"><p>No terminal open.</p><p><button data-a="term">New terminal</button></p></div>'; return; }
  const busy = x.agent && x.agent.kind === 'run';
  $('dBody').innerHTML = `<div class="term" id="dTerm">${x.lines.join('\n')}${busy ? '' : `\n<div class="in"><span class="p">${esc(dirName(x.cwd))} ❯</span>&nbsp;<input id="dIn" aria-label="Terminal input" autocomplete="off" spellcheck="false" value="${esc(x.input)}"></div>`}</div>`;
  const el = $('dTerm'); el.scrollTop = el.scrollHeight;
}
function renderChanges(t) {
  const rows = [], all = [];
  for (const [name, r] of Object.entries(t.repos)) {
    const files = [...r.commits.flatMap((c) => c.files.map((f) => ({ f, kind: 'committed' }))), ...r.dirty.map((f) => ({ f, kind: 'uncommitted' }))];
    if (!files.length) continue;
    rows.push(`<div class="repo">${name}</div>`);
    for (const x of files) { rows.push(`<div><span class="k ${DIFFS[x.f] && DIFFS[x.f][0].startsWith('@@ -0,0') ? 'a' : ''}">${DIFFS[x.f] && DIFFS[x.f][0].startsWith('@@ -0,0') ? 'A' : 'M'}</span>${esc(x.f)}</div>`); all.push({ repo: name, ...x }); }
  }
  if (!all.length) { $('dBody').innerHTML = '<div class="empty"><p>No changes yet. Changes in the task\'s repos show up here, committed or not.</p></div>'; return; }
  const diff = all.map((x) => [`<span class="h">${x.repo}/${esc(x.f)}  (${x.kind})</span>`, ...diffFor(x.f).map((l) => `<span class="${l[0] === '+' ? 'a' : l[0] === '-' ? 'x' : l.startsWith('@@') ? 'h' : ''}">${esc(l)}</span>`)].join('')).join('<span> </span>');
  $('dBody').innerHTML = `<div class="chg"><div class="files">${rows.join('')}</div><pre>${diff}</pre></div>`;
}
function renderRepos(t) {
  const names = Object.keys(t.repos);
  const cards = names.map((n) => {
    const r = t.repos[n], u = unpushed(r);
    return `<div class="repo"><b>${n}</b><span class="small">${branch(t)}</span>
      <span class="${r.dirty.length ? 'warn' : 'ok'}">${r.dirty.length ? `${r.dirty.length} uncommitted` : 'nothing uncommitted'}</span>
      <span class="${u ? 'bad' : 'ok'}">${u ? `${u} commit${u > 1 ? 's' : ''} not pushed` : r.commits.length ? 'pushed' : 'no commits yet'}</span>
      <div class="row"><button data-diff="${n}">Diff</button>${u ? `<button data-push="${n}">Push</button>` : ''}</div></div>`;
  });
  const about = `<div class="about"><b>Summary, time &amp; description</b><span class="small">${esc(t.open)} open · ${esc(t.work)} working</span>
    ${t.sum ? `<div class="sum">${esc(t.sum)}</div>` : '<span class="small">No summary yet: agents write one with tl summary.</span>'}
    ${t.sum && t.resume ? `<div><button data-a="agent" title="Opens a terminal in ${esc(short(WS))} and runs: ${esc(t.resume)}">Resume with agent</button></div>` : ''}</div>`;
  $('dRepos').innerHTML = about + `<b class="sec">Repos</b>` + (cards.join('') || '<p class="small">No repos in this task yet. They appear here on their own when the agent (or you) runs <code>tl add-repo web</code> in the terminal.</p>');
}

/* Terminal */
const out = (x, ...ls) => { x.lines.push(...ls); if (x.lines.length > 400) x.lines = x.lines.slice(-400); };
function repoAt(t, cwd) { const m = cwd.match(/\/\.tasks\/[^/]+\/(\w+)$/); return m && t.repos[m[1]] ? m[1] : null; }
function addRepo(t, name, x) {
  if (!ALL_REPOS.includes(name)) return { err: `tl: no repo named ${name} in the workspace (have: ${ALL_REPOS.join(', ')})` };
  if (!t.repos[name]) { t.repos[name] = { commits: [], dirty: [] }; tried('add'); }
  return { path: `${WS}/.tasks/${t.slug}/${name}` };
}
function run(t, x, line) {
  const cmd = line.trim();
  out(x, `<span class="p">${esc(dirName(x.cwd))} ❯</span> ${esc(cmd)}`);
  if (!cmd) return;
  const repo = repoAt(t, x.cwd);
  let m;
  if (x.agent && x.agent.kind === 'ask-push') {
    x.agent = null; x.status = 'idle'; x.label = 'zsh';
    if (/^y/i.test(cmd)) return run(t, x, 'git push');
    return out(x, 'Left unpushed.');
  }
  if (cmd === 'help') return out(x, '<span class="d">This demo understands: tl info | tl status | tl add-repo &lt;web|api|infra&gt; | cd "$(tl add-repo web)" | cd &lt;dir&gt; | ls | pwd | git status | git commit -am "msg" | git push | git log | claude | codex | kiro-cli | yarn dev | clear</span>');
  if (cmd === 'clear') { x.lines = []; return; }
  if (cmd === 'cat AGENTS.md' && x.cwd === WS) return out(x, ...NOTES);
  if (cmd === 'pwd') return out(x, x.cwd);
  if (cmd === 'ls') return out(x, repo ? 'README.md  package.json  src/  test/' : x.cwd === WS ? 'AGENTS.md  web/  api/  infra/' : '');
  if ((m = cmd.match(/^cd\s+"?\$\(tl add-repo (\S+)\)"?$/))) {
    const r = addRepo(t, m[1], x); if (r.err) return out(x, `<span class="r">${esc(r.err)}</span>`);
    x.cwd = r.path; return;
  }
  if ((m = cmd.match(/^cd\s*(.*)$/))) {
    const d = m[1].trim();
    if (!d || d === '~' || d === '~/code' || d === '..') { x.cwd = WS; return; }
    if (ALL_REPOS.includes(d.replace(/\/$/, '')) && x.cwd === WS) {
      x.cwd = WS; return out(x, `<span class="y">That's the workspace's own clone of ${esc(d)}. Work in a worktree for this task instead:\n  cd "$(tl add-repo ${esc(d.replace(/\/$/, ''))})"</span>`);
    }
    return out(x, `cd: no such file or directory: ${esc(d)}`);
  }
  if (cmd === 'tl info') {
    const names = Object.keys(t.repos);
    return out(x, `task        ${esc(t.title)}`, ...(t.desc ? [`            ${esc(t.desc)}`] : []), `branch      ${branch(t)}`, `workspace   ${WS}`, `notes       ${WS}/AGENTS.md  (read it first)`, `terminals   start in ${WS}`,
      ...(names.length ? names.map((n) => `repo        ${n}  ${WS}/.tasks/${t.slug}/${n}`) : ['repos       none yet']),
      ...(ALL_REPOS.filter((n) => !names.includes(n)).length ? [`can add     ${ALL_REPOS.filter((n) => !names.includes(n)).join(', ')}  (tl add-repo &lt;repo&gt;)`] : []));
  }
  if (cmd === 'tl status') {
    const names = Object.keys(t.repos);
    if (!names.length) return out(x, 'no repos in this task');
    return out(x, ...names.map((n) => { const r = t.repos[n]; return `${n.padEnd(6)} ${branch(t)}  ${r.dirty.length} uncommitted, ${unpushed(r)} unpushed`; }));
  }
  if ((m = cmd.match(/^tl add-repo (\S+)$/))) { const r = addRepo(t, m[1], x); return out(x, r.err ? `<span class="r">${esc(r.err)}</span>` : r.path); }
  if (cmd.startsWith('tl')) return out(x, '<span class="d">tl workspace | new | info | add-repo | status | patch | done | cancel | skills  (try: tl info)</span>');
  if (cmd.startsWith('git')) {
    if (!repo) return out(x, '<span class="r">fatal: not a git repository</span>' + (x.cwd === WS ? '\n<span class="d">tip: cd "$(tl add-repo web)"</span>' : ''));
    const r = t.repos[repo];
    if (cmd === 'git status') return out(x, `On branch ${branch(t)}`, ...(r.dirty.length ? ['Changes not staged for commit:', ...r.dirty.map((f) => `<span class="r">\tmodified:   ${esc(f)}</span>`)] : ['nothing to commit, working tree clean']));
    if (cmd === 'git log' || cmd.startsWith('git log')) return out(x, ...(r.commits.length ? r.commits.slice().reverse().map((c) => `<span class="d">${(c.msg.length * 7919).toString(16).slice(0, 7)}</span> ${esc(c.msg)}`) : ['<span class="d">(no commits on this branch beyond its base yet)</span>']));
    if ((m = cmd.match(/^git commit .*-m\s+["']?(.+?)["']?$/))) {
      if (!r.dirty.length) return out(x, 'nothing to commit, working tree clean');
      r.commits.push({ msg: m[1], files: r.dirty, pushed: false }); const n = r.dirty.length; r.dirty = [];
      return out(x, `[${branch(t)}] ${esc(m[1])}`, ` ${n} file${n > 1 ? 's' : ''} changed`);
    }
    if (cmd.startsWith('git push')) {
      if (!unpushed(r)) return out(x, 'Everything up-to-date');
      r.commits.forEach((c) => { c.pushed = true; }); tried('push');
      return out(x, `To github.com:acme/${repo}.git`, `<span class="g"> * [new branch]      ${branch(t)} -> ${branch(t)}</span>`);
    }
    if (cmd.startsWith('git add')) return;
    return out(x, '<span class="d">The demo knows: git status, git commit -am "msg", git push, git log</span>');
  }
  if (/^(claude|codex|kiro-cli|aider|gemini)\b/.test(cmd)) return agent(t, x, cmd.split(' ')[0]);
  if (cmd === 'yarn dev' || cmd === 'npm run dev') {
    if (!repo) return out(x, '<span class="r">error: no package.json here</span>');
    x.label = 'yarn'; x.status = 'busy';
    return out(x, '  VITE v6.2  ready in 412 ms', '  ➜  Local:   http://localhost:3000/', '<span class="d">(the demo leaves it running; open a New terminal for more work)</span>');
  }
  if ((m = cmd.match(/^echo (.*)$/))) return out(x, esc(m[1].replace(/^["']|["']$/g, '')));
  out(x, `zsh: command not found: ${esc(cmd.split(' ')[0])}  <span class="d">(type help)</span>`);
}
function agent(t, x, kind) {
  tried('agent');
  x.label = kind; x.status = 'busy'; x.agent = { kind: 'run' };
  const steps = [];
  const names = Object.keys(t.repos);
  if (!names.length) {
    steps.push('● Reading the task: tl info', '● Reading the workspace notes: AGENTS.md says web is the app and api its backend', '● The task has no repos yet. This needs the web app.', '$ cd "$(tl add-repo web)"', () => { addRepo(t, 'web', x); x.cwd = `${WS}/.tasks/${t.slug}/web`; });
  }
  steps.push(() => {
    const repo = repoAt(t, x.cwd) || Object.keys(t.repos)[0];
    const file = ['src/auth/callback.ts', 'src/auth/relay.ts', 'src/routes/export.ts', 'src/lib/csv.ts'].find((f) => !t.repos[repo].dirty.includes(f) && !t.repos[repo].commits.some((c) => c.files.includes(f))) || 'src/index.ts';
    t.repos[repo].dirty.push(file);
    return `<span class="g">✓</span> Edited ${repo}/${file}`;
  }, '● Running the tests', '<span class="g">✓</span> 48 passed', '<span class="y">? Commit and push? Over to you: the changes are in the Changes tab.</span>');
  let i = 0;
  const next = () => {
    if (!S.tasks.includes(t) || !t.terms.includes(x)) return;
    if (i >= steps.length) { x.agent = null; x.status = 'input'; render(); return; }
    const s = steps[i++];
    const r = typeof s === 'function' ? s() : s;
    if (r) out(x, r);
    render();
    setTimeout(next, reduced ? 50 : 700);
  };
  render(); setTimeout(next, reduced ? 50 : 500);
}

/* Dialogs */
function dialog(html, on) {
  const d = $('dDlg');
  d.innerHTML = html; d.showModal();
  d.onclick = (e) => { const b = e.target.closest('button[data-d]'); if (b) on(b.dataset.d, d); };
  d.querySelector('input,button')?.focus();
}
const lostLines = (t) => Object.entries(t.repos).flatMap(([n, r]) => {
  const u = unpushed(r), parts = [];
  if (u) parts.push(`${u} commit${u > 1 ? 's' : ''} not pushed`);
  if (r.dirty.length) parts.push(`${r.dirty.length} uncommitted change${r.dirty.length > 1 ? 's' : ''}`);
  return parts.length ? [`${n}: ${parts.join(', ')}`] : [];
});
function remove(t, outcome) {
  S.hist.unshift({ title: t.title, outcome, open: t.open || '1m', work: t.work || '0s', sum: t.sum, repos: Object.keys(t.repos) });
  S.tasks = S.tasks.filter((x) => x !== t);
  S.sel = S.tasks[0]?.id ?? null;
}
function doneDialog(t) {
  tried('done');
  const risks = lostLines(t), names = Object.keys(t.repos);
  if (risks.length) {
    dialog(`<h4>Not everything is pushed</h4><p>Done removes the worktrees. These repos still have work that isn't on the remote:</p><pre class="warnbox">${esc(risks.join('\n'))}</pre>
      <p>Push it from a terminal, or remove anyway: unpushed commits stay on the branch, and uncommitted changes are saved in git under refs/tasks/.</p>
      <div class="row"><button data-d="x">Cancel</button><button data-d="review">Review changes</button><button class="danger" data-d="force">Remove anyway</button></div>`, (a, d) => {
      d.close();
      if (a === 'review') { t.tab = 'chg'; tried('changes'); render(); }
      if (a === 'force') {
        const kept = Object.entries(t.repos).flatMap(([n, r]) => [...(unpushed(r) ? [`${n}: branch ${branch(t)} kept (unpushed commits)`] : []), ...(r.dirty.length ? [`${n}: uncommitted work saved as refs/tasks/${t.id}/${n}`] : [])]);
        remove(t, 'done'); render();
        dialog(`<h4>Task finished</h4><pre>${esc(['worktrees removed', ...kept].join('\n'))}</pre><div class="row"><button class="pri" data-d="ok">OK</button></div>`, (_, dd) => dd.close());
      }
    });
    return;
  }
  dialog(`<h4>Finish “${esc(t.title)}”?</h4><p>${names.length ? 'Everything is pushed. Done closes the task\'s terminals and removes its worktrees and local branches.' : 'Done closes the task\'s terminals and removes its folder.'}</p>
    <div class="row"><button data-d="x">Keep working</button><button class="pri" data-d="go">Done</button></div>`, (a, d) => {
    d.close(); if (a !== 'go') return;
    remove(t, 'done'); render();
  });
}
function cancelDialog(t) {
  const gone = Object.keys(t.repos).map((n) => `${n}: worktree, and local branch ${branch(t)}`).concat([`the task folder ${WS}/.tasks/${t.slug}`]);
  const lost = lostLines(t);
  dialog(`<h4>Cancel “${esc(t.title)}”?</h4><p>Closes its terminals and deletes:</p><pre>${esc(gone.join('\n'))}</pre>${lost.length ? `<p><b>This work will be lost</b></p><pre class="warnbox">${esc(lost.join('\n'))}</pre>` : ''}
    <p>Never touched: branches on the remote, the workspace's own clones.</p><div class="row"><button data-d="x">Keep task</button><button class="danger" data-d="go">Cancel task</button></div>`, (a, d) => {
    d.close(); if (a !== 'go') return;
    tried('cancel'); remove(t, 'cancelled'); render();
  });
}
// Finished tasks, as the app's History dialog lists them (kept on the Mac only).
function historyDialog() {
  tried('history');
  const row = (h) => `<li><b>${esc(h.title)}</b> <span class="${h.outcome === 'done' ? 'g' : 'y'}">${h.outcome}</span><br><span class="small">just now · ${esc(h.open)} open · ${esc(h.work)} working${h.repos.length ? ` · ${esc(h.repos.join(', '))}` : ''}</span>${h.sum ? `<div class="hsum">${esc(h.sum)}</div>` : ''}</li>`;
  dialog(`<h4>History</h4><p>Every task you finish or cancel, with its time and last summary. Kept on your Mac only (<code>tl history</code>).</p>
    ${S.hist.length ? `<ul class="hist">${S.hist.map(row).join('')}</ul>` : '<p class="small">Nothing yet: finish a task with Done, or cancel one.</p>'}
    <div class="row"><button class="pri" data-d="ok">Close</button></div>`, (_, d) => d.close());
}
function newDialog() {
  dialog(`<h4>New task</h4><input id="dNt" placeholder="Title, e.g. Fix flaky checkout test" maxlength="80"><textarea id="dNd" placeholder="Description (optional): what needs doing, links. Agents can read it with tl info." maxlength="400"></textarea>
    <p>Its terminal starts in your workspace, ${WS}. Repos join the task as the agent adds them.</p><div class="row"><button data-d="x">Cancel</button><button class="pri" data-d="go">Create task</button></div>`, (a, d) => {
    if (a !== 'go') return d.close();
    const title = $('dNt').value.trim(); if (!title) { $('dNt').focus(); return; }
    d.close();
    const slug = title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 24) + '-' + Math.random().toString(16).slice(2, 8);
    const t = { id: uid(), title, desc: $('dNd').value.trim(), slug, owned: true, open: '0s', work: '0s', sum: '', repos: {}, terms: [], tab: null };
    term(t, WS);
    S.tasks.unshift(t); S.sel = t.id; tried('new'); render(); focusTerm();
  });
}

/* Skills */
const SKILLS = [
  { name: 'tasklanes', desc: 'How to work in a task: tl info, then tl add-repo', path: '~/.tasklanes/skills/tasklanes/SKILL.md' },
  { name: 'release-checklist', desc: 'Version bump, changelog, tag', path: '~/.tasklanes/skills/release-checklist.md' },
];
function useSkill(i) {
  const t = cur(); if (!t) return;
  let x = t.terms.find((y) => y.id === t.tab);
  if (!x) { x = t.terms[0]; if (!x) return; t.tab = x.id; }
  if (x.agent && x.agent.kind === 'run') return;
  x.input = `Read and follow the skill in ${SKILLS[i].path} `;
  tried('skill'); render(); focusTerm();
}
const focusTerm = () => { const i = $('dIn'); if (i) { i.focus(); i.setSelectionRange(i.value.length, i.value.length); } };

/* Events */
const win = $('win');
// Drag a task to reorder it, within its own group (active or parked), as in the app.
let moving = null, moved = false;
const taskList = $('dTasks');
const clearMark = () => taskList.querySelectorAll('.drop-before,.drop-after').forEach((c) => c.classList.remove('drop-before', 'drop-after'));
taskList.addEventListener('pointerdown', (e) => {
  const c = e.button === 0 && e.pointerType === 'mouse' && e.target.closest('.card');
  moved = false;
  if (c) moving = { id: +c.dataset.sel, parked: c.classList.contains('parked'), y: e.clientY, on: false, to: null };
});
document.addEventListener('pointermove', (e) => {
  if (!moving || (!moving.on && Math.abs(e.clientY - moving.y) < 5)) return;
  moving.on = true; moving.to = null; clearMark();
  const cards = [...taskList.querySelectorAll('.card')].filter((c) => c.classList.contains('parked') === moving.parked);
  const box = taskList.getBoundingClientRect();
  if (!cards.length || e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom) return;
  const next = cards.find((c) => { const r = c.getBoundingClientRect(); return e.clientY < r.top + r.height / 2; });
  const el = next || cards[cards.length - 1];
  if (+el.dataset.sel === moving.id) return;
  moving.to = { id: +el.dataset.sel, after: !next };
  el.classList.add(next ? 'drop-before' : 'drop-after');
});
const endMove = (drop) => {
  const m = moving; moving = null;
  if (!m?.on) return;
  moved = true; clearMark();
  const task = S.tasks.find((x) => x.id === m.id);
  if (drop && m.to && task) {
    S.tasks = S.tasks.filter((x) => x !== task);
    S.tasks.splice(S.tasks.findIndex((x) => x.id === m.to.id) + (m.to.after ? 1 : 0), 0, task);
  }
  render();
};
document.addEventListener('pointerup', () => endMove(true));
document.addEventListener('pointercancel', () => endMove(false));
taskList.addEventListener('click', (e) => { if (moved) { e.stopPropagation(); moved = false; } });
win.addEventListener('click', (e) => {
  const b = e.target.closest('button'); const t = cur();
  if (!b) { if (e.target.closest('#dTerm')) focusTerm(); return; }
  if (b.dataset.sel) { S.sel = +b.dataset.sel; render(); return; }
  if (b.dataset.tab) { t.tab = b.dataset.tab === 'chg' ? 'chg' : +b.dataset.tab; if (t.tab === 'chg') tried('changes'); render(); if (t.tab !== 'chg') focusTerm(); return; }
  if (b.dataset.skill) { useSkill(+b.dataset.skill); return; }
  if (b.dataset.diff) { t.tab = 'chg'; tried('changes'); render(); return; }
  if (b.dataset.push) { const x = t.terms.find((y) => y.id === t.tab) || t.terms[0]; if (x) { x.cwd = `${WS}/.tasks/${t.slug}/${b.dataset.push}`; run(t, x, 'git push'); } render(); return; }
  switch (b.dataset.a) {
    case 'new': return newDialog();
    case 'history': return historyDialog();
    case 'term': { const x = term(t, WS); render(); focusTerm(); return x; }
    case 'agent': { if (!t.resume) return; const x = term(t, WS); run(t, x, t.resume); tried('agent'); render(); focusTerm(); return; }
    case 'park': t.terms = []; t.tab = null; t.parked = true; tried('park'); render(); return;
    case 'resume': { t.parked = false; const x = term(t, WS); render(); focusTerm(); return x; }
    case 'done': return doneDialog(t);
    case 'cancel': return cancelDialog(t);
  }
});
win.addEventListener('keydown', (e) => {
  if (e.target.id !== 'dIn' || e.key !== 'Enter') return;
  const t = cur(), x = t.terms.find((y) => y.id === t.tab);
  const v = e.target.value; x.input = '';
  run(t, x, v); render(); focusTerm();
});
win.addEventListener('input', (e) => {
  if (e.target.id !== 'dIn') return;
  const t = cur(), x = t.terms.find((y) => y.id === t.tab); if (x) x.input = e.target.value;
});
win.addEventListener('dragstart', (e) => { const b = e.target.closest('[data-skill]'); if (b) { e.dataTransfer.setData('text/x-skill', b.dataset.skill); e.dataTransfer.effectAllowed = 'copy'; } });
win.addEventListener('dragover', (e) => { const term = e.target.closest('#dTerm'); if (term && e.dataTransfer.types.includes('text/x-skill')) { e.preventDefault(); term.classList.add('drop'); } });
win.addEventListener('dragleave', (e) => { const term = e.target.closest('#dTerm'); if (term) term.classList.remove('drop'); });
win.addEventListener('drop', (e) => {
  const k = e.dataTransfer.getData('text/x-skill'); if (k === '') return;
  e.preventDefault(); useSkill(+k);
});
$('tries').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  if (!cur()) { S.sel = S.tasks[0]?.id; if (!S.sel) return; }
  if (b.dataset.run) {
    const t = b.dataset.run === 'tl add-repo api' || b.dataset.run === 'git push' ? (S.tasks.find((x) => x.title === 'Fix SSO callback 500') || cur()) : cur();
    S.sel = t.id; t.parked = false;
    let x = t.terms.find((y) => y.id === t.tab) || t.terms[0] || term(t, WS);
    if (x.agent && x.agent.kind === 'run') x = term(t, WS);
    t.tab = x.id;
    if (b.dataset.run === 'git push') { const r = Object.keys(t.repos).find((n) => unpushed(t.repos[n])); if (r) x.cwd = `${WS}/.tasks/${t.slug}/${r}`; }
    run(t, x, b.dataset.run); render();
    document.getElementById('win').scrollIntoView({ block: 'nearest', behavior: reduced ? 'auto' : 'smooth' });
  }
  if (b.dataset.go === 'changes') { cur().tab = 'chg'; tried('changes'); render(); }
});
$('dReset').addEventListener('click', () => { fresh(); document.querySelectorAll('#tries li').forEach((li) => li.classList.remove('done')); render(); });

fresh();
render();
