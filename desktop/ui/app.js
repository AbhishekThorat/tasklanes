// Task Switcher desktop page. Plain JS, no build step; talks to Rust over Tauri IPC.
// Everything from Rust or git is text: it goes through esc() or textContent, never raw into HTML.
// Strict mode matters: WebKit gives sloppy-mode functions declared in a block the wrong scope.
'use strict';
{
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const STATE_TXT = { idle: 'idle', busy: 'working', running: 'running', input: 'needs input', exited: 'exited' };
const RANK = ['input', 'busy', 'running', 'idle', 'exited'];
const store = { get(k) { try { return localStorage.getItem(k); } catch { return null; } }, set(k, v) { try { localStorage.setItem(k, v); } catch { /* ignore */ } } };
const T = window.__TAURI__;

const S = {
  data: null,              // state: { home, workspace, repos, tasks }
  sel: store.get('ts.sel'),
  tab: {},                 // taskId -> 'chg' | termId
  repos: {},               // taskId -> RepoView[]
  view: {},                // taskId -> {repo, mode, split, file, files, raw, loading}
  xt: new Map(),           // termId -> {term, fit, el, sub}
  banners: [],
};

// Rust errors arrive as {code, message}.
async function call(cmd, args = {}) {
  try { return await T.core.invoke(cmd, args); }
  catch (e) {
    const err = new Error(e?.message ?? String(e)); err.code = e?.code; throw err;
  }
}
function banner(msg) { S.banners.push(String(msg)); renderBanners(); }
function renderBanners() {
  $('banners').innerHTML = S.banners.map((b, i) => `<div class="banner"><span>${esc(b)}</span><button data-act="dismiss" data-i="${i}">Dismiss</button></div>`).join('');
}
const fail = (e) => banner(`${e.code ? e.code + ': ' : ''}${e.message}`);

const cur = () => S.data?.tasks.find((t) => t.id === S.sel) ?? null;
const taskState = (t) => t.terms.slice().sort((a, b) => RANK.indexOf(a.state) - RANK.indexOf(b.state))[0];
const home = (p) => (S.data?.home && p ? String(p).replace(/^\/Users\/[^/]+/, '~') : p);

// ---------- rendering ----------

function render() {
  const d = S.data; if (!d) return;
  const repos = d.repos.length ? ` · ${d.repos.map((r) => `${esc(r.name)} on ${esc(r.base)}`).join(', ')}` : '';
  $('meta').innerHTML = `${d.tasks.length} task${d.tasks.length === 1 ? '' : 's'}${d.workspace ? ` · <span class="mono">${esc(home(d.workspace))}</span>${repos}` : ' · no repos attached'}`;
  $('attachWs').hidden = !!d.workspace;
  if (S.sel && !cur()) S.sel = null;
  if (!S.sel && d.tasks.length) S.sel = d.tasks[0].id;
  store.set('ts.sel', S.sel ?? '');
  $('list').innerHTML = d.tasks.length ? d.tasks.map((t) => {
    const top = taskState(t);
    const txt = top ? `${top.label} · ${STATE_TXT[top.state]}` : 'no terminal';
    const kind = t.repos.length ? t.repos.map(esc).join(', ') : t.owned ? 'scratch folder' : esc(home(t.folder));
    return `<button class="card${t.id === S.sel ? ' sel' : ''}" data-act="select" data-id="${t.id}"><div class="t"><i class="dot ${top?.state ?? ''}"></i><span>${esc(t.title)}</span></div><div class="m">${kind}</div><div class="m">${esc(txt)}</div></button>`;
  }).join('') : '<p class="small" style="padding:8px">No tasks yet.</p>';
  const t = cur();
  $('addRepo').disabled = !t || !d.repos.length || t.repos.length >= d.repos.length;
  if (!t) {
    $('head').innerHTML = '<b>No task selected</b>'; $('tabs').innerHTML = ''; $('repos').innerHTML = '';
    $('chg').hidden = true; showTerm(null);
    $('empty').hidden = false;
    $('empty').innerHTML = '<p><b>Create a task</b> to get a folder and a terminal in it.</p><p>Start any harness there: <code>claude</code>, <code>kiro-cli</code>, <code>codex</code>, or just a shell. Code tasks add a git worktree per repo; other tasks need no repos at all.</p>';
    return;
  }
  $('empty').hidden = true;
  const where = t.owned ? 'scratch folder' : 'your folder';
  $('head').innerHTML = `<div><h2>${esc(t.title)}</h2><div class="mono br">${t.repos.length ? `${esc(t.branch)} · ` : ''}${esc(home(t.folder))} <span class="small">(${where})</span></div></div><div class="acts"><button data-act="reveal">Open folder</button><button data-act="copy" data-text="${esc(t.folder)}">Copy path</button><button data-act="done">Done</button></div>`;
  let tab = S.tab[t.id];
  const hasRepos = t.repos.length > 0;
  if (!(tab === 'chg' && hasRepos) && !t.terms.some((x) => x.id === tab)) tab = S.tab[t.id] = t.terms[0]?.id ?? (hasRepos ? 'chg' : null);
  const active = t.terms.find((x) => x.id === tab);
  $('tabs').innerHTML = (hasRepos ? `<button class="tab${tab === 'chg' ? ' on' : ''}" data-act="tab" data-tab="chg">± Changes</button>` : '')
    + t.terms.map((x) => `<button class="tab${x.id === tab ? ' on' : ''}" data-act="tab" data-tab="${x.id}" title="${esc(STATE_TXT[x.state])}"><i class="dot ${x.state}"></i>${x.n} ${esc(x.label)}<span class="x" data-act="close-term" data-tab="${x.id}" title="Close terminal">×</span></button>`).join('')
    + `<button class="tab" data-act="new-term" title="New terminal in this task">+</button><span class="sp"></span><button class="ctl" data-act="ctrl-c" ${active && active.state !== 'exited' ? '' : 'disabled'}>Ctrl-C</button>`;
  $('chg').hidden = tab !== 'chg';
  showTerm(tab === 'chg' ? null : active);
  if (!tab) { $('empty').hidden = false; $('empty').innerHTML = '<p>No terminal open. Press <b>+</b> to open one in this task.</p>'; }
  // The diff is drawn once per visit (and on its own buttons), not on every poll, so scrolling holds.
  if (tab === 'chg' && S.chgFor !== t.id) { S.chgFor = t.id; renderChanges(t); }
  if (tab !== 'chg') S.chgFor = null;
  renderRepos(t);
}

function renderRepos(t) {
  const rs = S.repos[t.id];
  if (!S.data.workspace) { $('repos').innerHTML = '<p class="small">No repos attached. This task is a plain folder; that is all many tasks need.</p><p class="small">For code tasks, use <b>Attach repos…</b> (top right) to pick the folder that holds your git repos.</p>'; return; }
  if (!t.repos.length) { $('repos').innerHTML = '<p class="small">No repos in this task. Use Add repo, or run <code>ts add-repo &lt;repo&gt;</code> in its terminal (any harness can).</p>'; return; }
  if (!rs) { $('repos').innerHTML = '<p class="small">Reading git status…</p>'; return; }
  $('repos').innerHTML = rs.map((r) => {
    const deps = !r.deps ? 'none needed' : r.deps.state === 'installed' ? 'installed' : r.deps.state === 'stale' ? 'lockfile changed, reinstall' : 'not installed';
    const changes = `${r.dirty.length ? `${r.dirty.length} uncommitted` : 'clean'}${r.unpushed ? ` · ${r.unpushed} unpushed` : r.ahead ? ' · pushed' : ''}`;
    return `<div class="repo"><div class="n"><span>${esc(r.repo)}</span><span class="mono" title="ahead / behind base">+${r.ahead} / −${r.behind}</span></div>
      <dl class="kv"><dt>changes</dt><dd class="${r.dirty.length || r.unpushed ? 'wa' : 'ok'}">${esc(changes)}</dd><dt>deps</dt><dd class="${!r.deps || r.deps.state === 'installed' ? 'ok' : 'wa'}">${esc(deps)}</dd><dt>last</dt><dd>${esc(r.lastCommit)}</dd></dl>
      ${r.dirty.length ? `<ul class="mono">${r.dirty.map((l) => `<li><i>${esc(l.slice(0, 2).trim() || '·')}</i><span>${esc(l.slice(3))}</span></li>`).join('')}</ul>` : ''}
      <div class="b"><button data-act="diff" data-repo="${esc(r.repo)}">Diff</button>${r.deps && r.deps.state !== 'installed' ? `<button data-act="install" data-repo="${esc(r.repo)}" data-folder="${esc(r.folder)}" data-cmd="${esc(r.deps.cmd)}">${esc(r.deps.cmd)}</button>` : ''}<button data-act="rm-repo" data-repo="${esc(r.repo)}">Remove</button></div></div>`;
  }).join('');
}

// ---------- terminals ----------

function ensureTerm(info) {
  let x = S.xt.get(info.id);
  if (x) return x;
  const el = document.createElement('div');
  el.hidden = true;
  $('termhost').appendChild(el);
  const term = new window.Terminal({ fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace', fontSize: 13, cursorBlink: true, scrollback: 5000, macOptionIsMeta: true, theme: { background: '#1d1f23', foreground: '#d9dadd' } });
  const fit = new window.FitAddon.FitAddon();
  term.loadAddon(fit);
  term.open(el);
  const ch = new T.core.Channel();
  ch.onmessage = (d) => term.write(d);
  x = { term, fit, el, sub: null, id: info.id };
  call('term_attach', { termId: info.id, onData: ch }).then((sub) => { x.sub = sub; fitTerm(x); }).catch(fail);
  term.onData((d) => call('term_input', { termId: info.id, data: d }).catch(() => undefined));
  term.onResize(({ cols, rows }) => call('term_resize', { termId: info.id, cols, rows }).catch(() => undefined));
  S.xt.set(info.id, x);
  return x;
}
const send = (termId, data) => call('term_input', { termId, data });
function fitTerm(x) { if (!x || x.el.hidden) return; try { x.fit.fit(); call('term_resize', { termId: x.id, cols: x.term.cols, rows: x.term.rows }).catch(() => undefined); } catch { /* not laid out yet */ } }
let shown = null;
function showTerm(info) {
  for (const [id, x] of S.xt) x.el.hidden = !info || id !== info.id;
  if (!info) { shown = null; return; }
  const x = ensureTerm(info);
  if (shown !== info.id) { shown = info.id; requestAnimationFrame(() => { fitTerm(x); x.term.focus(); }); }
}
function dropGoneTerms() {
  const live = new Set(S.data.tasks.flatMap((t) => t.terms.map((x) => x.id)));
  for (const [id, x] of S.xt) if (!live.has(id)) { x.term.dispose(); x.el.remove(); S.xt.delete(id); }
}
const roHost = new ResizeObserver(() => { if (shown) fitTerm(S.xt.get(shown)); });
roHost.observe($('termhost'));

// ---------- changes ----------

function parsePatch(repo, text) {
  const files = []; let f = null, o = 0, n = 0, inHunk = false;
  for (const line of text.split('\n')) {
    let m;
    if ((m = line.match(/^diff --git a\/(.*) b\/(.*)$/))) { f = { repo, p: m[2], from: m[1], k: 'M', rows: [], bin: false }; files.push(f); inHunk = false; continue; }
    if (!f) continue;
    if (!inHunk) {
      if (line.startsWith('new file mode')) f.k = 'A';
      else if (line.startsWith('deleted file mode')) { f.k = 'D'; f.p = f.from; }
      else if (line.startsWith('rename from')) f.k = 'R';
      else if (line.startsWith('Binary files') || line.startsWith('GIT binary patch')) f.bin = true;
    }
    if ((m = line.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/))) { o = +m[1]; n = +m[2]; inHunk = true; f.rows.push({ t: '@', s: line }); continue; }
    if (!inHunk || f.bin) continue;
    const c = line[0], s = line.slice(1);
    if (c === '+') f.rows.push({ t: '+', s, o: '', n: n++ });
    else if (c === '-') f.rows.push({ t: '-', s, o: o++, n: '' });
    else if (c === ' ') f.rows.push({ t: ' ', s, o: o++, n: n++ });
  }
  return files;
}
const MAX_ROWS = 4000;
function unified(rows) { return rows.slice(0, MAX_ROWS).map((r) => r.t === '@' ? `<tr class="hunk"><td class="ln"></td><td class="ln"></td><td>${esc(r.s)}</td></tr>` : `<tr class="${r.t === '+' ? 'add' : r.t === '-' ? 'del' : ''}"><td class="ln">${r.o}</td><td class="ln">${r.n}</td><td>${r.t === ' ' ? ' ' : r.t} ${esc(r.s)}</td></tr>`).join(''); }
function split(rows) {
  let h = ''; rows = rows.slice(0, MAX_ROWS);
  for (let i = 0; i < rows.length;) {
    const r = rows[i];
    if (r.t === '@') { h += `<tr class="hunk"><td colspan="4">${esc(r.s)}</td></tr>`; i++; continue; }
    if (r.t === ' ') { h += `<tr><td class="ln">${r.o}</td><td>${esc(r.s)}</td><td class="ln">${r.n}</td><td>${esc(r.s)}</td></tr>`; i++; continue; }
    const D = [], A = [];
    while (rows[i] && rows[i].t === '-') D.push(rows[i++]);
    while (rows[i] && rows[i].t === '+') A.push(rows[i++]);
    for (let j = 0; j < Math.max(D.length, A.length); j++) {
      const dl = D[j], a = A[j];
      h += `<tr><td class="ln">${dl ? dl.o : ''}</td><td class="${dl ? 'del' : 'nil'}">${dl ? esc(dl.s) : ''}</td><td class="ln">${a ? a.n : ''}</td><td class="${a ? 'add' : 'nil'}">${a ? esc(a.s) : ''}</td></tr>`;
    }
  }
  return h;
}
const view = (t) => (S.view[t.id] ??= { repo: '', mode: 'all', split: false, file: null, files: null, raw: '', loading: false });
const gitCmd = (v) => v.mode === 'all' ? 'git diff --merge-base <base>  + untracked' : v.mode === 'committed' ? 'git diff <base>...HEAD' : 'git diff HEAD  + untracked';
async function loadDiff(t) {
  const v = view(t); v.loading = true; renderChanges(t);
  try {
    const res = await call('diff', { taskId: t.id, mode: v.mode, repo: v.repo || null });
    v.raw = res.map((x) => `# repo: ${x.repo}\n${x.patch}`).join('\n');
    v.files = res.flatMap((x) => parsePatch(x.repo, x.patch));
  } catch (e) { fail(e); v.files = []; }
  v.loading = false;
  if (cur()?.id === t.id && S.tab[t.id] === 'chg') renderChanges(t);
}
function renderChanges(t) {
  const v = view(t);
  if (!v.files && !v.loading) { loadDiff(t); return; }
  const list = v.files ?? [];
  const key = (f) => `${f.repo}:${f.p}`;
  if (!list.some((f) => key(f) === v.file)) v.file = list[0] ? key(list[0]) : null;
  const f = list.find((x) => key(x) === v.file);
  const seg = (act, opts, val) => `<span class="seg">${opts.map(([k, l]) => `<button data-act="${act}" data-v="${esc(k)}" class="${k === val ? 'on' : ''}">${esc(l)}</button>`).join('')}</span>`;
  let grp = '';
  const files = v.loading && !v.files ? '<div class="empty">Loading…</div>' : list.length ? list.map((x) => {
    const g = x.repo !== grp && !v.repo ? `<div class="grp small">${esc(x.repo)}</div>` : ''; grp = x.repo;
    return g + `<button class="file${key(x) === v.file ? ' on' : ''}" data-act="file" data-v="${esc(key(x))}"><i class="k-${x.k}">${x.k}</i><span>${esc(x.p)}</span></button>`;
  }).join('') : '<div class="empty">No changes for this selection.</div>';
  const adds = f ? f.rows.filter((r) => r.t === '+').length : 0, dels = f ? f.rows.filter((r) => r.t === '-').length : 0;
  const body = !f ? '<div class="empty">Select a file.</div>' : f.bin ? `<div class="fh"><span>${esc(f.repo)}/${esc(f.p)}</span></div><div class="empty">Binary file changed.</div>`
    : `<div class="fh"><span>${esc(f.repo)}/${esc(f.p)}</span><span><b>+${adds}</b> <s>−${dels}</s></span></div><table>${v.split ? split(f.rows) : unified(f.rows)}</table>${f.rows.length > MAX_ROWS ? `<div class="empty">Showing the first ${MAX_ROWS} lines. Copy the patch for the rest.</div>` : ''}`;
  $('chg').innerHTML = `<div class="bar">${t.repos.length > 1 ? seg('v-repo', [['', 'All repos'], ...t.repos.map((r) => [r, r])], v.repo) : ''}${seg('v-mode', [['all', 'All'], ['committed', 'Committed'], ['uncommitted', 'Uncommitted']], v.mode)}${seg('v-split', [['u', 'Unified'], ['s', 'Split']], v.split ? 's' : 'u')}<button data-act="reload-diff">${v.loading ? 'Loading…' : 'Refresh'}</button><button data-act="copy-patch" ${list.length ? '' : 'disabled'}>Copy patch</button><span class="cmd mono">${esc(gitCmd(v))}</span></div>
    <div class="chgb"><div class="files">${files}</div><div class="diff">${body}</div></div>`;
}

// ---------- dialogs ----------

function modal(html, onAct) {
  const d = $('dlg'); d.innerHTML = html; if (!d.open) d.showModal();
  d.onclick = (e) => { if (e.target === d) return d.close(); const b = e.target.closest('[data-a]'); if (b) onAct(b.dataset.a, d, b); };
  d.onsubmit = (e) => { e.preventDefault(); onAct('submit', d); };
}

function newTaskDialog() {
  const repos = S.data.repos;
  let folder = '';
  const draw = () => modal(`<form><h3>New task</h3><input type="text" id="nt" placeholder="e.g. Fix flaky date picker, or Draft the Q3 report" maxlength="200" required autocomplete="off">
    <fieldset class="where"><legend class="small">Where it lives</legend>
      <label><input type="radio" name="where" value="scratch" ${folder ? '' : 'checked'}> A new scratch folder <span class="small">(Done removes it, after asking about anything in it)</span></label>
      <label><input type="radio" name="where" value="folder" ${folder ? 'checked' : ''}> A folder I already have <span class="small">(never deleted)</span></label>
      <div class="pick"><button type="button" data-a="pick">Choose folder…</button><span class="mono small" id="ntFolder">${esc(folder ? home(folder) : 'none chosen')}</span></div>
    </fieldset>
    ${repos.length ? `<div class="small">Repos (optional): a worktree each, from origin's base, <code>.env.local</code> linked, nothing installed.</div>
    ${repos.map((r) => `<label><input type="checkbox" value="${esc(r.name)}"> ${esc(r.name)} <span class="small">from ${esc(r.base)}</span></label>`).join('')}`
    : '<div class="small">No repos attached, so this is a plain folder task. Attach repos from the top bar for code tasks.</div>'}
    <div class="row"><button type="button" data-a="cancel">Cancel</button><button class="pri" type="submit" id="ntGo">Create</button></div></form>`, async (a, d) => {
    if (a === 'cancel') return d.close();
    if (a === 'pick') {
      const title = $('nt').value;
      const p = await call('pick_folder').catch((e) => { fail(e); return null; });
      if (p) folder = p;
      draw(); $('nt').value = title;
      return;
    }
    if (a !== 'submit') return;
    const title = $('nt').value.trim(); if (!title) return $('nt').focus();
    const where = d.querySelector('input[name=where]:checked').value;
    if (where === 'folder' && !folder) { $('ntFolder').textContent = 'choose a folder first'; return; }
    const sel = [...d.querySelectorAll('input[type=checkbox]:checked')].map((x) => x.value);
    $('ntGo').disabled = true; $('ntGo').textContent = 'Creating…';
    try {
      const r = await call('create_task', { title, repos: sel, folder: where === 'folder' ? folder : null });
      d.close(); S.sel = r.task.id; if (r.term) S.tab[r.task.id] = r.term.id;
      await refresh(); await refreshRepos();
    } catch (e) { d.close(); fail(e); }
  });
  draw();
  setTimeout(() => $('nt')?.focus(), 30);
}

function addRepoDialog(t) {
  const left = S.data.repos.filter((r) => !t.repos.includes(r.name));
  modal(`<div class="in"><h3>Add a repo to this task</h3><p class="small">Creates a worktree on <code>${esc(t.branch)}</code> in the task folder and links <code>.env.local</code>. Nothing is installed.</p>
    ${left.map((r) => `<button data-a="add" data-repo="${esc(r.name)}">${esc(r.name)} <span class="small">from ${esc(r.base)}</span></button>`).join('')}
    <div class="row"><button data-a="cancel">Cancel</button></div></div>`, async (a, d, b) => {
    d.close();
    if (a !== 'add') return;
    try { await call('add_repo', { taskId: t.id, repo: b.dataset.repo }); await refresh(); await refreshRepos(); } catch (e) { fail(e); }
  });
}

// Done: one confirm; then, only if something would be lost, a second ask that names it.
function doneDialog(t) {
  const finish = async (force, leftovers) => {
    try {
      const r = await call('done', { taskId: t.id, force, leftovers });
      const lines = r.repos.map((x) => `${x.repo}: worktree removed, branch ${x.branch}${x.reason ? ` (${x.reason})` : ''}${x.safetyRef ? `\n  uncommitted work saved at ${x.safetyRef}` : ''}${x.archived ? `\n  kept files copied to ${home(x.archived)}` : ''}`);
      if (r.archived) lines.push(`files moved to ${home(r.archived)}`);
      if (r.deleted.length) lines.push(`deleted: ${r.deleted.join(', ')}`);
      lines.push(r.folderRemoved ? `removed ${home(r.folder)}` : `your folder stays: ${home(r.folder)}`);
      modal(`<div class="in"><h3>Task finished</h3><pre>${esc(lines.join('\n'))}</pre><div class="row"><button class="pri" data-a="ok">OK</button></div></div>`, (a, d) => d.close());
      delete S.repos[t.id]; delete S.view[t.id]; S.sel = null;
      await refresh();
    } catch (e) { fail(e); }
  };
  const askAgain = (chk) => {
    const risks = chk.risks.length ? `<h4>Not everything is pushed</h4><pre>${esc(chk.risks.map((x) => `${x.repo}: ${x.why}`).join('\n'))}</pre>
      <p class="small">Nothing is lost from git: unpushed commits stay on the local branch, and uncommitted work is saved under <code>refs/tasks/…</code>. To push first, cancel and run <code>git push</code> in a terminal tab.</p>` : '';
    const left = chk.leftovers.length ? `<h4>Files in the task folder, outside git</h4><pre>${esc(chk.leftovers.join('\n'))}</pre>
      <label><input type="radio" name="lo" value="archive" checked> Archive them <span class="small">(moved to <code>${esc(home(S.data.home))}/archive/</code>)</span></label>
      <label><input type="radio" name="lo" value="delete"> Delete them</label>` : '';
    modal(`<div class="in"><h3>Before “${esc(t.title)}” is finished</h3>${risks}${left}
      <div class="row"><button data-a="cancel">Cancel</button>${chk.risks.length ? '<button data-a="review">Review changes</button>' : ''}<button class="${chk.risks.length ? 'danger' : 'pri'}" data-a="go">${chk.risks.length ? 'Remove anyway' : 'Finish'}</button></div></div>`, (a, d) => {
      const lo = d.querySelector('input[name=lo]:checked')?.value ?? null;
      d.close();
      if (a === 'go') finish(chk.risks.length > 0, lo);
      if (a === 'review') { S.tab[t.id] = 'chg'; S.chgFor = null; view(t).files = null; render(); }
    });
  };
  const what = t.repos.length ? 'removes its worktrees with their installs (a branch is deleted only if everything on it is pushed or merged)' : t.owned ? 'removes its scratch folder' : 'forgets the task; your folder and its files stay';
  modal(`<div class="in"><h3>Finish “${esc(t.title)}”?</h3><p class="small">Closes this task's terminals (stopping anything running in them) and ${what}. If anything would be lost, you'll be asked again first.</p>
    <div class="row"><button data-a="cancel">Cancel</button><button class="pri" data-a="go">Done</button></div></div>`, async (a, d) => {
    if (a !== 'go') return d.close();
    let chk;
    try { chk = await call('done_check', { taskId: t.id }); } catch (e) { d.close(); return fail(e); }
    if (chk.risks.length || chk.leftovers.length) return askAgain(chk);
    d.close(); finish(false, null);
  });
}

async function attachWorkspace() {
  const p = await call('pick_folder');
  if (!p) return;
  await call('init_workspace', { path: p });
  await refresh();
}

// ---------- actions ----------

const shq = (s) => `'${String(s).replace(/'/g, `'\\''`)}'`;
async function openTerm(t) {
  const info = await call('open_term', { taskId: t.id });
  S.tab[t.id] = info.id; await refresh();
  return info;
}

document.addEventListener('click', async (e) => {
  const el = e.target.closest('[data-act]'); if (!el || el.closest('dialog')) return;
  const t = cur();
  try {
    switch (el.dataset.act) {
      case 'select': S.sel = el.dataset.id; S.chgFor = null; render(); refreshRepos(); break;
      case 'new-task': newTaskDialog(); break;
      case 'attach-ws': await attachWorkspace(); break;
      case 'add-repo': if (t) addRepoDialog(t); break;
      case 'dismiss': S.banners.splice(+el.dataset.i, 1); renderBanners(); break;
      case 'copy': await navigator.clipboard.writeText(el.dataset.text); el.textContent = 'Copied'; setTimeout(() => { el.textContent = 'Copy path'; }, 1200); break;
      case 'reveal': await call('reveal', { taskId: t.id }); break;
      case 'done': if (t) doneDialog(t); break;
      case 'tab': S.tab[t.id] = el.dataset.tab; if (el.dataset.tab === 'chg') { view(t).files = null; S.chgFor = null; } render(); break;
      case 'close-term': e.stopPropagation(); await call('close_term', { termId: el.dataset.tab }); await refresh(); break;
      case 'new-term': await openTerm(t); break;
      case 'ctrl-c': await send(S.tab[t.id], '\x03'); break;
      case 'diff': S.tab[t.id] = 'chg'; S.chgFor = null; Object.assign(view(t), { repo: el.dataset.repo, files: null }); render(); break;
      case 'install': {
        let info = t.terms.find((x) => x.state === 'idle');
        if (!info) info = await openTerm(t);
        S.tab[t.id] = info.id; render();
        await send(info.id, `cd ${shq(el.dataset.folder)} && ${el.dataset.cmd}\r`);
        break;
      }
      case 'rm-repo':
        await call('remove_repo', { taskId: t.id, repo: el.dataset.repo });
        delete S.repos[t.id]; await refresh(); await refreshRepos(); break;
      case 'v-repo': Object.assign(view(t), { repo: el.dataset.v, files: null }); renderChanges(t); break;
      case 'v-mode': Object.assign(view(t), { mode: el.dataset.v, files: null }); renderChanges(t); break;
      case 'v-split': view(t).split = el.dataset.v === 's'; renderChanges(t); break;
      case 'file': view(t).file = el.dataset.v; renderChanges(t); break;
      case 'reload-diff': view(t).files = null; renderChanges(t); break;
      case 'copy-patch': await navigator.clipboard.writeText(view(t).raw); el.textContent = 'Copied'; break;
    }
  } catch (err) { fail(err); }
});

// ---------- polling ----------

async function refresh() {
  S.data = await call('state');
  dropGoneTerms();
  render();
}
let reposBusy = false;
async function refreshRepos() {
  const t = cur(); if (!t || reposBusy || !t.repos.length) return;
  reposBusy = true;
  try { S.repos[t.id] = await call('repos', { taskId: t.id }); if (cur()?.id === t.id) renderRepos(t); }
  catch (e) { if (e.code !== 'NO_TASK') fail(e); }
  finally { reposBusy = false; }
}

window.addEventListener('error', (e) => call('debug_log', { msg: `error: ${e.message} at ${e.filename}:${e.lineno}` }).catch(() => undefined));
window.addEventListener('unhandledrejection', (e) => call('debug_log', { msg: `unhandled: ${e.reason?.message ?? e.reason}` }).catch(() => undefined));
// For the smoke test (ui/smoke.js): the page's own functions, driven the way clicks drive them.
window.TS = { S, call, refresh, refreshRepos, render, cur, ensureTerm, send };

// A call made while the page is still loading can stall in WKWebView, so the first one waits for
// `load` and is retried if it doesn't answer.
const firstCall = () => new Promise((resolve, reject) => {
  let done = false;
  const attempt = (n) => {
    call('state').then((d) => { if (!done) { done = true; resolve(d); } }, (e) => { if (!done) { done = true; reject(e); } });
    setTimeout(() => { if (!done && n < 20) attempt(n + 1); }, 500);
  };
  attempt(0);
});

async function boot() {
  if (!T?.core) { document.body.textContent = 'This page runs inside the Task Switcher app.'; return; }
  try { S.data = await firstCall(); render(); } catch (e) { return fail(e); }
  refreshRepos();
  setInterval(() => refresh().catch(fail), 2000);
  setInterval(refreshRepos, 4000);
  const smoke = await call('smoke_mode').catch(() => null);
  if (smoke) { const sc = document.createElement('script'); sc.src = 'smoke.js'; document.body.appendChild(sc); }
}
if (document.readyState === 'complete') boot(); else window.addEventListener('load', boot, { once: true });
}
