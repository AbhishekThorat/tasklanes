// Tasklanes desktop page. Plain JS, no build step; talks to Rust over Tauri IPC.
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
  focus: store.get('ts.focus') === '1',  // side panels hidden
  skills: [],
  guard: [],               // workspace clones with uncommitted changes
  guardOff: '',            // the warning the user dismissed (until it changes)
  moving: false,           // a task card is being dragged: the list isn't redrawn under it
};
function applyFocus() { $('app').classList.toggle('focus', S.focus); }
function toggleFocus() { S.focus = !S.focus; store.set('ts.focus', S.focus ? '1' : ''); render(); }
// Shortcuts the menu bar can't carry, caught before xterm sees them. The menu's own (⌘T, ⌘W, ⌘N,
// ⌘⇧F, …) arrive as `menu` events: see shortcut().
//   ⌃T new terminal · ⌃Tab / ⌃⇧Tab and ⌘⇧] / ⌘⇧[ next / previous terminal · ⌘1…⌘9 that terminal
document.addEventListener('keydown', (e) => {
  let act = null;
  const k = e.key.toLowerCase();
  if (e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && k === 't') act = 'new-term';
  else if (e.ctrlKey && !e.metaKey && !e.altKey && e.key === 'Tab') act = e.shiftKey ? 'prev-term' : 'next-term';
  else if (e.metaKey && e.shiftKey && !e.ctrlKey && !e.altKey && (e.code === 'BracketRight' || e.code === 'BracketLeft')) act = e.code === 'BracketRight' ? 'next-term' : 'prev-term';
  else if (e.metaKey && !e.shiftKey && !e.ctrlKey && !e.altKey && /^Digit[1-9]$/.test(e.code)) act = `term-${e.code.slice(5)}`;
  if (!act) return;
  e.preventDefault(); e.stopPropagation();
  shortcut(act).catch(fail);
}, true);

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
// "3h 20m", "12m", "45s": same as the CLI's fmt_dur.
const dur = (ms) => {
  const s = Math.floor((ms || 0) / 1000), d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60);
  return d ? `${d}d ${h}h` : h ? `${h}h ${String(m).padStart(2, '0')}m` : m ? `${m}m` : `${s}s`;
};
const ago = (iso) => { const ms = Date.now() - Date.parse(iso); return Number.isFinite(ms) ? `${dur(Math.max(0, ms))} ago` : ''; };

// ---------- rendering ----------

function render() {
  const d = S.data; if (!d) return;
  const repos = d.repos.length ? ` · ${d.repos.map((r) => `${esc(r.name)} on ${esc(r.base)}`).join(', ')}` : '';
  $('meta').innerHTML = `${d.tasks.length} task${d.tasks.length === 1 ? '' : 's'}${d.workspace ? repos : ' · no workspace: tasks start in their own folder'}`;
  $('wsBtn').innerHTML = d.workspace ? `Workspace <span class="mono">${esc(home(d.workspace))}</span>` : 'Choose workspace…';
  if (S.sel && !cur()) S.sel = null;
  if (!S.sel && d.tasks.length) S.sel = (d.tasks.find((t) => !t.parked) ?? d.tasks[0]).id;
  store.set('ts.sel', S.sel ?? '');
  const card = (t) => {
    const top = taskState(t);
    const txt = `${t.parked ? 'parked' : top ? `${top.label} · ${STATE_TXT[top.state]}` : 'no terminal'} · ${dur(t.openMs)}`;
    const kind = t.repos.length ? t.repos.map(esc).join(', ') : t.owned ? 'scratch folder' : esc(home(t.folder));
    const tip = t.summary ? ` title="${esc(t.summary)}"` : '';
    return `<button class="card${t.id === S.sel ? ' sel' : ''}${t.parked ? ' parked' : ''}" data-act="select" data-id="${t.id}"${tip}><div class="t"><i class="dot ${top?.state ?? ''}"></i><span>${esc(t.title)}</span></div><div class="m">${kind}</div><div class="m">${esc(txt)}</div></button>`;
  };
  // Parked tasks go in a group at the bottom, folded unless the selected task is one of them.
  const parked = d.tasks.filter((t) => t.parked);
  const open = S.parkedOpen || parked.some((t) => t.id === S.sel);
  if (!S.moving) $('list').innerHTML = d.tasks.length ? d.tasks.filter((t) => !t.parked).map(card).join('')
    + (parked.length ? `<button class="grp" data-act="parked-toggle" aria-expanded="${open}">${open ? '▾' : '▸'} Parked <span class="small">${parked.length}</span></button>${open ? parked.map(card).join('') : ''}` : '')
    : '<p class="small" style="padding:8px">No tasks yet.</p>';
  const t = cur();
  $('main').classList.toggle('notask', !t);
  applyFocus();
  if (!t) {
    $('head').innerHTML = '<b>No task selected</b>'; $('tabs').innerHTML = ''; $('repos').innerHTML = ''; $('about').innerHTML = '';
    $('chg').hidden = true; showTerm(null);
    $('empty').hidden = false;
    $('empty').innerHTML = `<p><b>Create a task</b>: a title and, if you like, a description.</p><p>Its terminal starts ${d.workspace ? `in your workspace, <code>${esc(home(d.workspace))}</code>` : 'in its own folder (choose a workspace in the top bar for code tasks)'}. Start any harness there: <code>claude</code>, <code>codex</code>, <code>kiro-cli</code>, or just a shell.</p><p>Drag the <b>tasklanes</b> skill onto the terminal: it tells the harness to run <code>tl add-repo &lt;repo&gt;</code> and work in that worktree, never in the workspace's own clones. Repos show up on the right as the harness adds them.</p>${d.workspace ? `<p>Tip: an <code>AGENTS.md</code> in the workspace root saying what each repo does helps the harness pick the right ones; <code>tl info</code> points it there.</p>` : ''}`;
    return;
  }
  $('empty').hidden = true;
  // One row: title, branch, actions. Everything else about the task is in Task details.
  $('head').innerHTML = `<div><h2 title="${esc(t.title)}">${esc(t.title)}</h2>${t.repos.length ? `<div class="mono br" title="${esc(t.branch)}">${esc(t.branch)}</div>` : ''}</div>
    <div class="acts">${t.parked ? '<button class="pri" data-act="resume" title="Back in the list, with a new terminal in the task">Resume</button>' : '<button data-act="park" title="Set it aside: closes its terminals; worktrees, branches and files stay">Park</button>'}${t.cwd ? '<button data-act="cwd-reset" title="New terminals start in the default folder again">Reset folder</button>' : '<button data-act="cwd-pick" title="New terminals of this task start in a folder you choose">Work in folder…</button>'}<button data-act="reveal">Open folder</button><button data-act="done" title="Finish: checks everything is committed and pushed, then removes the worktrees">Done</button><button class="danger" data-act="cancel-task" title="Delete everything this task made, after confirming">Cancel task</button></div>`;
  let tab = S.tab[t.id];
  const hasRepos = t.repos.length > 0;
  if (!(tab === 'chg' && hasRepos) && !t.terms.some((x) => x.id === tab)) tab = S.tab[t.id] = t.terms[0]?.id ?? (hasRepos ? 'chg' : null);
  const active = t.terms.find((x) => x.id === tab);
  $('tabs').innerHTML = (hasRepos ? `<button class="tab${tab === 'chg' ? ' on' : ''}" data-act="tab" data-tab="chg">± Changes</button>` : '')
    + t.terms.map((x) => `<button class="tab${x.id === tab ? ' on' : ''}" data-act="tab" data-tab="${x.id}" title="${esc(STATE_TXT[x.state])}"><i class="dot ${x.state}"></i>${x.n} ${esc(x.label)}<span class="x" data-act="close-term" data-tab="${x.id}" title="Close terminal">×</span></button>`).join('')
    + `<button class="tab" data-act="new-term" title="New terminal in this task">+</button><span class="sp"></span><button class="ctl" data-act="ctrl-c" ${active && active.state !== 'exited' ? '' : 'disabled'}>Ctrl-C</button><button class="ctl" data-act="focus" title="${S.focus ? 'Show the side panels' : 'Give the terminal the whole window'} (⌘⇧F)">${S.focus ? '⤡' : '⤢'}</button>`;
  $('chg').hidden = tab !== 'chg';
  $('termhost').inert = tab === 'chg'; // no clicks, scrolls or focus behind the diff
  showTerm(tab === 'chg' ? null : active);
  if (!tab) {
    $('empty').hidden = false;
    $('empty').innerHTML = t.parked
      ? `<p><b>Parked.</b> Its terminals are closed; worktrees, branches and files are as you left them.</p><p><b>Resume</b> opens a terminal in <code>${esc(home(t.startDir))}</code>. Most harnesses pick up where they stopped: <code>claude --continue</code>, <code>codex resume --last</code>.</p>`
      : '<p>No terminal open. Press <b>+</b> to open one in this task.</p>';
  }
  // The diff is drawn once per visit (and on its own buttons), not on every poll, so scrolling holds.
  if (tab === 'chg' && S.chgFor !== t.id) { S.chgFor = t.id; renderChanges(t); }
  if (tab !== 'chg') S.chgFor = null;
  renderAbout(t);
  renderRepos(t);
}

// Task details: folded sections (About, Repos) stay as the user left them.
// About starts folded (its heading shows the time); Repos starts open.
const SEC = { about: store.get('ts.sec.about') === '1', repos: store.get('ts.sec.repos') !== '0' };
function renderSec(id, key, label) {
  const el = $(id); el.innerHTML = `<span aria-hidden="true">${SEC[key] ? '▾' : '▸'}</span> ${label}`;
  el.setAttribute('aria-expanded', String(SEC[key]));
  $(key).hidden = !SEC[key];
}

function renderAbout(t) {
  renderSec('secAbout', 'about', `Summary, time &amp; description <span class="small">${dur(t.openMs)} open</span>`);
  const where = t.cwd ? ' (your folder)' : !t.owned ? ' (task folder)' : '';
  const path = (p) => `<button class="path mono" data-act="copy-path" data-v="${esc(p)}" title="Copy the full path">${esc(home(p))}</button>`;
  const sum = t.summary
    ? `<div class="sum">${esc(t.summary)}</div><div class="small">${esc(ago(t.summaryAt))}</div>${t.resume ? `<div class="small">Runs <code>${esc(t.resume)}</code> in ${esc(home(t.startDir))}</div><button class="agent-resume" data-act="agent-resume" title="Opens a terminal in ${esc(home(t.startDir))} and runs: ${esc(t.resume)}">Resume with agent</button>` : ''}`
    : '<p class="small">No summary yet: agents write one with <code>tl summary</code> (the tasklanes skill asks them to).</p>';
  $('about').innerHTML = `<dl class="kv"><dt>time</dt><dd title="Open: since the task was made, less parked time. Working: while a program in its terminals was printing.">${dur(t.openMs)} open · ${dur(t.workMs)} working${t.parked ? ' · parked' : ''}</dd>
    ${t.repos.length ? `<dt>branch</dt><dd class="mono">${esc(t.branch)}</dd>` : ''}<dt>terminals</dt><dd>${path(t.startDir)}${where ? `<span class="small">${where}</span>` : ''}</dd></dl>
    <h3>Summary</h3>${sum}${t.description ? `<h3>Description</h3><div class="desc">${esc(t.description)}</div>` : ''}`;
}

function renderRepos(t) {
  renderSec('secRepos', 'repos', `Repos <span class="small">${t.repos.length || ''}</span>`);
  const rs = S.repos[t.id];
  if (!S.data.workspace) { $('repos').innerHTML = '<p class="small">No repos attached. This task is a plain folder; that is all many tasks need.</p><p class="small">For code tasks, use <b>Attach repos…</b> (top right) to pick the folder that holds your git repos.</p>'; return; }
  if (!t.repos.length) { $('repos').innerHTML = '<p class="small">No repos in this task yet. They appear here when the harness runs <code>tl add-repo &lt;repo&gt;</code> in the task\'s terminal.</p>'; return; }
  if (!rs) { $('repos').innerHTML = '<p class="small">Reading git status…</p>'; return; }
  $('repos').innerHTML = rs.map((r) => {
    const deps = !r.deps ? 'none needed' : r.deps.state === 'installed' ? 'installed' : r.deps.state === 'stale' ? 'lockfile changed, reinstall' : 'not installed';
    const changes = `${r.dirty.length ? `${r.dirty.length} uncommitted` : 'clean'}${r.unpushed ? ` · ${r.unpushed} unpushed` : r.ahead ? ' · pushed' : ''}`;
    return `<div class="repo"><div class="n"><span>${esc(r.repo)}</span><span class="mono" title="commits ahead / behind ${esc(r.base)}">+${r.ahead} / −${r.behind}</span></div>
      <dl class="kv"><dt>folder</dt><dd><button class="path mono" data-act="copy-path" data-v="${esc(r.folder)}" title="Copy the full path">${esc(home(r.folder))}</button></dd><dt>base</dt><dd class="mono">${esc(r.base)}</dd>${r.fetchError ? `<dt></dt><dd class="wa" title="Tasklanes fetches origin/${esc(r.base)} before diffs and Done. Diff and Done use the older copy until a fetch works.">origin/${esc(r.base)} from ${esc(r.baseDate ? new Date(r.baseDate).toLocaleDateString() : 'an unknown date')} · couldn't update: ${esc(r.fetchError)}</dd>` : ''}<dt>changes</dt><dd class="${r.dirty.length || r.unpushed ? 'wa' : 'ok'}">${esc(changes)}</dd><dt>deps</dt><dd class="${!r.deps || r.deps.state === 'installed' ? 'ok' : 'wa'}">${esc(deps)}</dd><dt>last</dt><dd>${esc(r.lastCommit)}</dd></dl>
      ${r.dirty.length ? `<ul class="mono">${r.dirty.map((l) => `<li><i>${esc(l.slice(0, 2).trim() || '·')}</i><span>${esc(l.slice(3))}</span></li>`).join('')}</ul>` : ''}
      <div class="b"><button data-act="term-in" data-repo="${esc(r.repo)}">Terminal here</button><button data-act="diff" data-repo="${esc(r.repo)}">Diff</button>${r.deps && r.deps.state !== 'installed' ? `<button data-act="install" data-repo="${esc(r.repo)}" data-folder="${esc(r.folder)}" data-cmd="${esc(r.deps.cmd)}">${esc(r.deps.cmd)}</button>` : ''}<button data-act="rm-repo" data-repo="${esc(r.repo)}">Remove</button></div></div>`;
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
  x = { term, fit, el, sub: null, id: info.id, renderer: 'dom', gl: null, glLost: [] };
  // A fit before the renderer has measured the font does nothing (the terminal would stay 80x24
  // until the window resized), so fit again once it has drawn.
  const first = term.onRender(() => { first.dispose(); fitTerm(x); });
  call('term_attach', { termId: info.id, onData: ch }).then((sub) => { x.sub = sub; fitTerm(x); }).catch(fail);
  term.onData((d) => call('term_input', { termId: info.id, data: d }).catch(() => undefined));
  term.onResize(({ cols, rows }) => call('term_resize', { termId: info.id, cols, rows }).catch(() => undefined));
  S.xt.set(info.id, x);
  return x;
}
const send = (termId, data) => call('term_input', { termId, data });
// Only the shown terminal draws on the GPU (much faster for TUIs that redraw a lot); hidden ones
// fall back to xterm's DOM renderer, which draws nothing while hidden. One WebGL context at a time
// keeps the app far under WebKit's limit (~16), and each show starts from a fresh glyph atlas
// (see gpuWatch for why that matters). A lost context isn't restored in place either: the addon
// is thrown away and a fresh one (new canvas, context and atlas) is made while the tab shows.
function glOn(x) {
  if (x.gl || x.renderer.startsWith('dom (')) return; // already on, or WebGL gave up for this tab
  let gl;
  try {
    gl = new window.WebglAddon.WebglAddon();
    x.term.loadAddon(gl);
  } catch (e) {
    try { gl?.dispose(); } catch { /* half made */ }
    x.renderer = `dom (webgl failed: ${e?.message ?? e})`;
    call('debug_log', { msg: `webgl unavailable: ${e?.message ?? e}` }).catch(() => undefined);
    return;
  }
  x.gl = gl; x.renderer = 'webgl';
  const lost = () => {
    if (x.gl !== gl) return; // already replaced (the addon also fires onContextLoss 3 s later)
    glOff(x);
    // A context that keeps dying (no GPU at all) stays on the DOM renderer.
    const now = Date.now(); x.glLost = x.glLost.filter((t) => now - t < 60000).concat(now);
    if (x.glLost.length > 5) { x.renderer = 'dom (webgl context lost)'; return; }
    setTimeout(() => { if (!x.el.hidden && S.xt.get(x.id) === x) glOn(x); }, 250);
  };
  gl._renderer?._canvas?.addEventListener('webglcontextlost', lost);
  gl.onContextLoss(lost);
  x.term.refresh(0, x.term.rows - 1);
}
function glOff(x) {
  if (!x.gl) return;
  const gl = x.gl; x.gl = null;
  if (x.renderer === 'webgl') x.renderer = 'dom';
  try { gl.dispose(); } catch { /* a lost context can throw on cleanup */ }
  x.term.refresh(0, x.term.rows - 1);
}
// After macOS restarts WebKit's GPU process under the page, canvases drawn there come back blank,
// and no event says so. xterm's WebGL renderer rasterizes glyphs onto such canvases (its texture
// atlas, shared by terminals with the same font) and uploads them as textures: from then on it
// uploads blank glyphs, so backgrounds and the cursor draw and text doesn't, and a resize reuses
// the same atlas. So a canvas made like an atlas page holds a pixel of a known colour, read back
// every few seconds; when it has gone, the shown terminal gets a fresh addon, with a new atlas.
// Hidden terminals hold no addon (see glOn), so they draw from a new atlas when shown.
const gpuWatch = (() => {
  const want = [17, 34, 51, 255];
  let ctx = null;
  const arm = () => {
    const c = document.createElement('canvas'); c.width = c.height = 512; // atlas-page size: GPU-backed
    ctx = c.getContext('2d', { alpha: true });
    if (!ctx) return;
    ctx.fillStyle = `rgb(${want.slice(0, 3).join(',')})`; ctx.fillRect(0, 0, 1, 1);
    c.addEventListener('contextlost', () => w.check());
    c.addEventListener('contextrestored', () => w.check());
  };
  const w = { resets: 0, check() {
    if (!ctx) return;
    let p; try { p = ctx.getImageData(0, 0, 1, 1).data; } catch { p = []; }
    if (want.every((v, i) => p[i] === v)) return;
    w.resets++;
    call('debug_log', { msg: `gpu reset detected (${w.resets}): fresh renderer for the shown terminal` }).catch(() => undefined);
    arm(); // a new canvas: the old one may stay blank for good
    const x = shown && S.xt.get(shown);
    if (x?.gl) { glOff(x); glOn(x); }
  }, // for the smoke test: what a GPU process restart does to a canvas
  wipe() { ctx?.clearRect(0, 0, 1, 1); } };
  arm();
  setInterval(() => { if (!document.hidden) w.check(); }, 3000);
  return w;
})();
function fitTerm(x) { if (!x || x.el.hidden) return; try { x.fit.fit(); call('term_resize', { termId: x.id, cols: x.term.cols, rows: x.term.rows }).catch(() => undefined); } catch { /* not laid out yet */ } }
let shown = null;
function showTerm(info) {
  for (const [id, x] of S.xt) if (!info || id !== info.id) { x.el.hidden = true; glOff(x); }
  if (!info) { shown = null; return; }
  const x = ensureTerm(info);
  x.el.hidden = false; // a terminal made just now starts hidden; fitting skips hidden ones
  glOn(x);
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
// The diff and repo card draw from what git has now; this then fetches each repo's base and
// redraws if a fetch ran, so a slow or dead network never holds up the screen.
async function syncBase(t, force) {
  if (!t.repos.length) return;
  const v = view(t);
  if (v.syncing) return;
  v.syncing = true; if (cur()?.id === t.id && S.tab[t.id] === 'chg' && v.files) renderChanges(t);
  try {
    if (await call('sync_base', { taskId: t.id, force })) {
      await refreshRepos();
      if (cur()?.id === t.id && S.tab[t.id] === 'chg' && !v.loading) v.files = null;
    }
  } catch (e) { if (e.code !== 'NO_TASK') fail(e); }
  v.syncing = false;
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
    : `<div class="fh"><span>${esc(f.repo)}/${esc(f.p)}</span><span><b>+${adds}</b> <s>−${dels}</s></span></div>${v.split ? `<table class="split"><colgroup><col class="n"><col><col class="n"><col></colgroup>${split(f.rows)}</table>` : `<table>${unified(f.rows)}</table>`}${f.rows.length > MAX_ROWS ? `<div class="empty">Showing the first ${MAX_ROWS} lines. Copy the patch for the rest.</div>` : ''}`;
  $('chg').innerHTML = `<div class="bar">${t.repos.length > 1 ? seg('v-repo', [['', 'All repos'], ...t.repos.map((r) => [r, r])], v.repo) : ''}${seg('v-mode', [['all', 'All'], ['committed', 'Committed'], ['uncommitted', 'Uncommitted']], v.mode)}${seg('v-split', [['u', 'Unified'], ['s', 'Split']], v.split ? 's' : 'u')}<button data-act="reload-diff">${v.loading ? 'Loading…' : v.syncing ? 'Fetching…' : 'Refresh'}</button><button data-act="copy-patch" ${list.length ? '' : 'disabled'}>Copy patch</button><span class="cmd mono">${esc(gitCmd(v))}</span></div>
    <div class="chgb"><div class="files">${files}</div><div class="diff">${body}</div></div>`;
}

// ---------- dialogs ----------

function modal(html, onAct) {
  const d = $('dlg'); d.innerHTML = html; if (!d.open) d.showModal();
  d.onclick = (e) => { if (e.target === d) return d.close(); const b = e.target.closest('[data-a]'); if (b) onAct(b.dataset.a, d, b); };
  d.onsubmit = (e) => { e.preventDefault(); onAct('submit', d); };
}

function newTaskDialog() {
  const ws = S.data.workspace;
  modal(`<form><h3>New task</h3><input type="text" id="nt" placeholder="Title, e.g. Fix flaky date picker" maxlength="200" required autocomplete="off">
    <textarea id="ntDesc" placeholder="Description (optional): what needs doing, links, acceptance criteria. Harnesses can read it with tl info." maxlength="4000"></textarea>
    <p class="hint">${ws ? `Its terminal starts in your workspace, <code>${esc(home(ws))}</code>. Repos join the task as the work becomes clear: the harness runs <code>tl add-repo &lt;repo&gt;</code> and they appear on the right.` : 'No workspace chosen, so it starts in its own folder. Choose a workspace in the top bar for code tasks.'}</p>
    <div class="row"><button type="button" data-a="cancel">Cancel</button><button class="pri" type="submit" id="ntGo">Create</button></div></form>`, async (a, d) => {
    if (a === 'cancel') return d.close();
    if (a !== 'submit') return;
    const title = $('nt').value.trim(); if (!title) return $('nt').focus();
    const description = $('ntDesc').value.trim() || null;
    $('ntGo').disabled = true; $('ntGo').textContent = 'Creating…';
    try {
      const r = await call('create_task', { title, description });
      d.close(); S.sel = r.task.id; if (r.term) S.tab[r.task.id] = r.term.id;
      await refresh(); await refreshRepos();
    } catch (e) { d.close(); fail(e); }
  });
  setTimeout(() => $('nt')?.focus(), 30);
}

// Done: one confirm; then, only if something would be lost, a second ask that names it.
function doneDialog(t) {
  const finish = async (force, leftovers) => {
    // Fetching, closing terminals and removing worktrees each take a while: list them as they start.
    const steps = ['Starting'];
    const draw = () => modal(`<div class="in"><h3>Finishing “${esc(t.title)}”…</h3><ul class="steps">${steps.map((x, i) => `<li class="${i === steps.length - 1 ? 'cur' : ''}">${i === steps.length - 1 ? '…' : '✓'} ${esc(x)}</li>`).join('')}</ul></div>`, () => {});
    draw();
    const off = await T.event.listen('done-progress', (e) => { if (e.payload[0] === t.id) { steps.push(e.payload[1]); draw(); } });
    try {
      const r = await call('done', { taskId: t.id, force, leftovers });
      const lines = r.repos.map((x) => `${x.repo}: worktree removed, branch ${x.branch}${x.reason ? ` (${x.reason})` : ''}${x.safetyRef ? `\n  uncommitted work saved at ${x.safetyRef}` : ''}${x.archived ? `\n  kept files copied to ${home(x.archived)}` : ''}`);
      if (r.archived) lines.push(`files moved to ${home(r.archived)}`);
      if (r.deleted.length) lines.push(`deleted: ${r.deleted.join(', ')}`);
      lines.push(r.folderRemoved ? `removed ${home(r.folder)}` : `your folder stays: ${home(r.folder)}`);
      modal(`<div class="in"><h3>Task finished</h3><pre>${esc(lines.join('\n'))}</pre><div class="row"><button class="pri" data-a="ok">OK</button></div></div>`, (a, d) => d.close());
      delete S.repos[t.id]; delete S.view[t.id]; S.sel = null;
      await refresh();
    } catch (e) { $('dlg').close(); fail(e); }
    finally { off(); }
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
    <div class="row"><button data-a="cancel">Cancel</button><button class="pri" data-a="go">Done</button></div></div>`, async (a, d, b) => {
    if (a !== 'go') return d.close();
    let chk;
    b.disabled = true; b.textContent = 'Checking origin…';
    try { chk = await call('done_check', { taskId: t.id }); } catch (e) { d.close(); return fail(e); }
    if (chk.risks.length || chk.leftovers.length) return askAgain(chk);
    d.close(); finish(false, null);
  });
}

// Cancel: one confirm that names everything that will be deleted, and any work that would be lost.
async function cancelDialog(t) {
  let chk;
  try { chk = await call('done_check', { taskId: t.id }); } catch (e) { return fail(e); }
  const gone = t.repos.map((r) => `${r}: worktree, and local branch ${t.branch}`);
  if (t.owned) gone.push(`the task folder ${home(chk.folder)}${chk.leftovers.length ? `, with ${chk.leftovers.join(', ')}` : ''}`);
  const lost = chk.risks.length ? `<h4>This work will be lost</h4><pre>${esc(chk.risks.map((x) => `${x.repo}: ${x.why}`).join('\n'))}</pre>` : '';
  const kept = ['branches on the remote', "the workspace's own clones"];
  if (t.cwd) kept.push(`your folder ${home(t.cwd)}`);
  if (!t.owned) kept.push(`your folder ${home(t.folder)}`);
  modal(`<div class="in"><h3>Cancel “${esc(t.title)}”?</h3><p class="small">Closes its terminals (stopping anything running in them) and deletes:</p>
    <pre>${esc(gone.length ? gone.join('\n') : 'nothing on disk: the task is just forgotten')}</pre>${lost}
    <p class="small">Never touched: ${esc(kept.join(', '))}.</p>
    <div class="row"><button data-a="keep">Keep task</button><button class="danger" data-a="go" id="cxGo">Cancel task</button></div></div>`, async (a, d) => {
    if (a !== 'go') return d.close();
    $('cxGo').disabled = true; $('cxGo').textContent = 'Cancelling…';
    try {
      const r = await call('cancel', { taskId: t.id });
      const lines = r.repos.map((x) => `${x}: worktree removed`).concat(r.branchesDeleted.map((b) => `deleted branch ${b}`));
      lines.push(r.folderRemoved ? `removed ${home(r.folder)}` : `your folder stays: ${home(r.folder)}`);
      modal(`<div class="in"><h3>Task cancelled</h3><pre>${esc(lines.join('\n'))}</pre><div class="row"><button class="pri" data-a="ok">OK</button></div></div>`, (_, dd) => dd.close());
      delete S.repos[t.id]; delete S.view[t.id]; S.sel = null;
      await refresh();
    } catch (e) { d.close(); fail(e); }
  });
}

// Finished tasks (Done or Cancel), newest first, from ~/.tasklanes/history.jsonl. Local only.
async function historyDialog() {
  let list;
  try { list = await call('history'); } catch (e) { return fail(e); }
  const when = (iso) => { const d = new Date(iso); return Number.isNaN(+d) ? '' : d.toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }); };
  const done = list.filter((h) => h.outcome === 'done');
  const total = (k) => dur(done.reduce((n, h) => n + h[k], 0));
  const row = (h) => `<li class="h ${h.outcome === 'done' ? '' : 'cx'}"><div class="t"><b>${esc(h.title)}</b><span class="oc ${h.outcome === 'done' ? 'ok' : 'wa'}">${esc(h.outcome)}</span></div>
    <div class="small">${esc(when(h.endedAt))} · ${dur(h.openMs)} open · ${dur(h.workMs)} working${h.repos.length ? ` · ${esc(h.repos.join(', '))}` : ''}</div>
    ${h.summary ? `<div class="sum">${esc(h.summary)}</div>` : ''}${h.description ? `<div class="desc">${esc(h.description)}</div>` : ''}</li>`;
  // Quoted; a leading = + - @ is defused so a spreadsheet doesn't run it as a formula.
  const csvCell = (v) => `"${String(v ?? '').replace(/^[=+\-@]/, "'$&").replace(/"/g, '""')}"`;
  const csv = () => [['ended', 'title', 'outcome', 'open_minutes', 'working_minutes', 'repos', 'branch', 'summary', 'description'].join(',')]
    .concat(list.map((h) => [h.endedAt, h.title, h.outcome, Math.round(h.openMs / 60000), Math.round(h.workMs / 60000), h.repos.join(' '), h.branch, h.summary, h.description].map(csvCell).join(','))).join('\n');
  modal(`<div class="in hist"><h3>History</h3>
    <p class="small">${list.length ? `${list.length} finished task${list.length > 1 ? 's' : ''}${done.length ? ` · done: ${total('openMs')} open, ${total('workMs')} working` : ''}. ` : ''}Kept on this Mac only (<code>tl history</code>).</p>
    ${list.length ? `<ul class="hlist">${list.map(row).join('')}</ul>` : '<p class="small">Nothing yet: tasks appear here when you mark them Done or cancel them.</p>'}
    <div class="row">${list.length ? '<button class="danger" data-a="clear" id="hClear">Clear history…</button><span class="sp"></span><button data-a="csv" id="hCsv">Copy as CSV</button>' : ''}<button class="pri" data-a="ok">Close</button></div></div>`, async (a, d, b) => {
    if (a === 'csv') { await navigator.clipboard.writeText(csv()); b.textContent = 'Copied'; return; }
    if (a === 'clear') {
      if (b.dataset.sure !== '1') { b.dataset.sure = '1'; b.textContent = 'Delete all history'; return; }
      try { await call('clear_history'); } catch (e) { d.close(); return fail(e); }
      return historyDialog();
    }
    d.close();
  });
}

// The workspace: the folder holding your clones. Choosing it again re-scans for new repos.
async function chooseWorkspace() {
  const p = await call('pick_folder');
  if (!p) return;
  await call('init_workspace', { path: p });
  await refresh();
}

async function pickTaskFolder(t) {
  const p = await call('pick_folder');
  if (!p) return;
  await call('set_task_cwd', { taskId: t.id, path: p });
  await refresh();
  banner(`New terminals of “${t.title}” start in ${home(p)}. Open one with +.`);
}

// ---------- skills ----------

// Control characters dropped: a crafted file name must not be able to press Enter at a prompt.
const skillLine = (p) => `Read and follow the skill in ${String(p).replace(/[\x00-\x1f\x7f-\x9f]/g, '')} `;
function renderSkills() {
  $('skills').innerHTML = S.skills.length ? S.skills.map((k, i) => `<button class="skill${k.builtin ? ' builtin' : ''}" data-act="use-skill" data-i="${i}" title="Drag onto a terminal, or click to type it into the current one:\n${esc(skillLine(k.path))}"><b>${esc(k.name)}</b><span class="small">${esc(k.description)}</span></button>`).join('')
    : '<p class="small" style="padding:4px 6px">No skills yet. Use Folder to add some.</p>';
}
async function refreshSkills() {
  try { S.skills = await call('skills'); renderSkills(); } catch (e) { fail(e); }
}
// Types the skill line at the prompt of the task's terminal, without pressing Enter. Pasting
// (not typing) lets the program treat it as one paste.
function useSkill(k) {
  const t = cur(); if (!t) return banner('Select a task first.');
  let id = S.tab[t.id];
  if (!t.terms.some((x) => x.id === id)) { id = t.terms[0]?.id; if (!id) return banner('Open a terminal in this task first (+).'); S.tab[t.id] = id; render(); }
  const x = S.xt.get(id) ?? ensureTerm(t.terms.find((y) => y.id === id));
  x.term.paste(skillLine(k.path)); x.term.focus();
}
// Dragging works two ways, because macOS gives a window either native file drops (with real
// paths, which the page's own drag-and-drop never sees) or in-page drag-and-drop, not both:
// - Files from Finder or another app arrive as Tauri drag-drop events. Dropped on a terminal,
//   their paths are typed at the prompt, quoted the way Terminal.app does it, so agent CLIs
//   (Claude Code, Codex, ...) pick up dropped images and files as they do there.
// - Skills are dragged with plain pointer events.
const termHost = $('termhost');
const overTerminal = (x, y) => {
  if (termHost.inert || $('chg').hidden === false) return false;
  const r = termHost.getBoundingClientRect();
  return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
};
const showDrop = (label) => {
  if (label) { termHost.dataset.drop = label; termHost.classList.add('drop'); }
  else termHost.classList.remove('drop');
};
// Backslash-escapes what a shell would split or expand, as Terminal.app does for drops.
const shellPath = (p) => String(p).replace(/[\x00-\x1f\x7f]/g, '').replace(/[ !"#$&'()*;<>?[\\\]`{|}^~]/g, '\\$&');
function typePaths(paths) {
  const t = cur(); if (!t) return banner('Select a task first.');
  let id = S.tab[t.id];
  if (!t.terms.some((x) => x.id === id)) { id = t.terms[0]?.id; if (!id) return banner('Open a terminal in this task first (+).'); S.tab[t.id] = id; render(); }
  const x = S.xt.get(id) ?? ensureTerm(t.terms.find((y) => y.id === id));
  x.term.paste(paths.map(shellPath).join(' ') + ' '); x.term.focus();
}
// Tauri reports the drop point in points from the page's top-left on macOS; other platforms
// report physical pixels, so fall back to dividing by the pixel ratio when it's off the page.
const dropPoint = (pos) => {
  const x = pos?.x ?? 0, y = pos?.y ?? 0;
  return x <= innerWidth && y <= innerHeight ? [x, y] : [x / devicePixelRatio, y / devicePixelRatio];
};
if (T?.event?.listen) {
  let dragPaths = [];
  T.event.listen('tauri://drag-enter', ({ payload }) => { dragPaths = payload?.paths ?? []; });
  T.event.listen('tauri://drag-over', ({ payload }) => {
    if (!dragPaths.length) return;
    showDrop(overTerminal(...dropPoint(payload?.position)) ? `Drop to type ${dragPaths.length === 1 ? 'its path' : `${dragPaths.length} paths`} at the prompt` : '');
  });
  T.event.listen('tauri://drag-leave', () => { dragPaths = []; showDrop(''); });
  T.event.listen('tauri://drag-drop', ({ payload }) => {
    showDrop(''); dragPaths = [];
    const paths = payload?.paths ?? [];
    if (!paths.length) return;
    if (!overTerminal(...dropPoint(payload?.position))) return banner('Drop files onto a terminal to type their paths.');
    typePaths(paths);
  });
}
{
  let drag = null; // { k, x, y, ghost, moved }
  let swallowClick = false;
  document.addEventListener('pointerdown', (e) => {
    const el = e.button === 0 && e.target.closest?.('.skill');
    if (!el) return;
    drag = { k: S.skills[+el.dataset.i], x: e.clientX, y: e.clientY, ghost: null, moved: false };
  });
  document.addEventListener('pointermove', (e) => {
    if (!drag) return;
    if (!drag.moved && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 5) return;
    if (!drag.moved) {
      drag.moved = true;
      drag.ghost = document.createElement('div');
      drag.ghost.className = 'drag-ghost';
      drag.ghost.textContent = drag.k?.name ?? 'skill';
      document.body.append(drag.ghost);
      document.body.classList.add('dragging');
    }
    drag.ghost.style.transform = `translate(${e.clientX + 12}px, ${e.clientY + 10}px)`;
    showDrop(overTerminal(e.clientX, e.clientY) ? 'Drop to hand this skill to the terminal' : '');
  });
  const end = (e, cancelled) => {
    if (!drag) return;
    const d = drag; drag = null;
    if (!d.moved) return; // a plain click: the click handler types it
    d.ghost.remove(); document.body.classList.remove('dragging'); showDrop('');
    swallowClick = true; setTimeout(() => { swallowClick = false; }, 0);
    if (!cancelled && d.k && overTerminal(e.clientX, e.clientY)) useSkill(d.k);
  };
  document.addEventListener('pointerup', (e) => end(e, false));
  document.addEventListener('pointercancel', (e) => end(e, true));
  document.addEventListener('click', (e) => { if (swallowClick) { e.stopPropagation(); e.preventDefault(); swallowClick = false; } }, true);
}

// ---------- task order ----------

// Drag a task card up or down the list. It stays in its own group (active or parked): dragging
// never parks or resumes anything.
{
  let drag = null; // { id, parked, x, y, ghost, to: { anchor, after } }
  let swallowClick = false;
  const list = $('list');
  const clearMark = () => list.querySelectorAll('.drop-before,.drop-after').forEach((c) => c.classList.remove('drop-before', 'drop-after'));
  // Where a drop at (x, y) would put the card; null outside the list or its group.
  const target = (x, y) => {
    const box = list.getBoundingClientRect();
    if (x < box.left || x > box.right || y < box.top || y > box.bottom) return null;
    const cards = [...list.querySelectorAll('.card')].filter((c) => c.classList.contains('parked') === drag.parked);
    if (!cards.length || y < cards[0].getBoundingClientRect().top - 24 || y > cards[cards.length - 1].getBoundingClientRect().bottom + 24) return null;
    const next = cards.find((c) => { const r = c.getBoundingClientRect(); return y < r.top + r.height / 2; });
    const el = next ?? cards[cards.length - 1];
    return { el, anchor: el.dataset.id, after: !next };
  };
  const stop = () => {
    const d = drag; drag = null;
    if (!d?.ghost) return d;
    d.ghost.remove(); document.body.classList.remove('dragging'); clearMark();
    S.moving = false;
    swallowClick = true; setTimeout(() => { swallowClick = false; }, 0);
    return d;
  };
  const move = async (id, { anchor, after }) => {
    // Show the new order at once; the registry's copy follows.
    const ts = S.data.tasks, task = ts.find((t) => t.id === id);
    if (!task || id === anchor) return render();
    const rest = ts.filter((t) => t !== task), i = rest.findIndex((t) => t.id === anchor);
    if (i >= 0) { rest.splice(i + (after ? 1 : 0), 0, task); S.data.tasks = rest; }
    render();
    try { await call('move_task', { taskId: id, anchorId: anchor, after }); } finally { await refresh(); }
  };
  list.addEventListener('pointerdown', (e) => {
    const el = e.button === 0 && e.target.closest('.card');
    if (el) drag = { id: el.dataset.id, parked: el.classList.contains('parked'), x: e.clientX, y: e.clientY, ghost: null, to: null };
  });
  document.addEventListener('pointermove', (e) => {
    if (!drag) return;
    if (!drag.ghost) {
      if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 5) return;
      drag.ghost = document.createElement('div');
      drag.ghost.className = 'drag-ghost';
      drag.ghost.textContent = S.data.tasks.find((t) => t.id === drag.id)?.title ?? 'task';
      document.body.append(drag.ghost);
      document.body.classList.add('dragging');
      S.moving = true;
    }
    drag.ghost.style.transform = `translate(${e.clientX + 12}px, ${e.clientY + 10}px)`;
    // A long list scrolls when the pointer nears its top or bottom.
    const box = list.getBoundingClientRect();
    if (e.clientY < box.top + 28) list.scrollTop -= 12; else if (e.clientY > box.bottom - 28) list.scrollTop += 12;
    clearMark();
    const to = target(e.clientX, e.clientY);
    drag.to = to && { anchor: to.anchor, after: to.after };
    if (to && to.anchor !== drag.id) to.el.classList.add(to.after ? 'drop-after' : 'drop-before');
  });
  document.addEventListener('pointerup', () => {
    const d = stop(); if (!d?.ghost) return; // a plain click selects the task
    if (d.to) move(d.id, d.to).catch(fail); else render();
  });
  document.addEventListener('pointercancel', () => { if (stop()?.ghost) render(); });
  // Esc drops nothing. Capture: the key mustn't reach the terminal.
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !drag?.ghost) return;
    e.preventDefault(); e.stopPropagation(); stop(); render();
  }, true);
  document.addEventListener('click', (e) => { if (swallowClick) { e.stopPropagation(); e.preventDefault(); swallowClick = false; } }, true);
}

// ---------- the main-clone guard ----------

function renderGuard() {
  const g = S.guard ?? [];
  const sig = g.map((x) => `${x.repo}:${x.changes}`).join(',');
  const el = $('guard');
  el.hidden = !g.length || sig === S.guardOff;
  if (el.hidden) return;
  el.innerHTML = `<span>Uncommitted changes in the workspace's own clone${g.length > 1 ? 's' : ''}: ${esc(g.map((x) => `${x.repo} (${x.changes})`).join(', '))}. Task work belongs in a task's worktree (<code>tl add-repo &lt;repo&gt;</code>), not in the main clones, where other tasks can see it.</span><button data-act="guard-off" data-sig="${esc(sig)}">Dismiss</button>`;
}
let guardBusy = false;
async function refreshGuard() {
  if (guardBusy) return; guardBusy = true;
  try { S.guard = await call('dirty_clones'); renderGuard(); } catch { /* next poll */ } finally { guardBusy = false; }
}

// ---------- actions ----------

const shq = (s) => `'${String(s).replace(/'/g, `'\\''`)}'`;
async function openTerm(t, repo) {
  // A terminal in a parked task resumes it.
  const info = await call(t.parked && !repo ? 'resume' : 'open_term', { taskId: t.id, repo: repo ?? null });
  S.tab[t.id] = info.id; await refresh();
  return info;
}

document.addEventListener('click', async (e) => {
  const el = e.target.closest('[data-act]'); if (!el || el.closest('dialog')) return;
  const t = cur();
  try {
    switch (el.dataset.act) {
      case 'select': S.sel = el.dataset.id; S.chgFor = null; render(); refreshRepos(); syncBase(cur(), false); break;
      case 'new-task': newTaskDialog(); break;
      case 'history': await historyDialog(); break;
      case 'workspace': await chooseWorkspace(); break;
      case 'cwd-pick': await pickTaskFolder(t); break;
      case 'cwd-reset': await call('set_task_cwd', { taskId: t.id, path: null }); await refresh(); break;
      case 'cancel-task': if (t) await cancelDialog(t); break;
      case 'use-skill': { const k = S.skills[+el.dataset.i]; if (k) useSkill(k); break; }
      case 'skills-folder': await call('reveal_skills'); setTimeout(refreshSkills, 1500); break;
      case 'guard-off': S.guardOff = el.dataset.sig; renderGuard(); break;
      case 'park': if (t) parkDialog(t); break;
      case 'sec': { const k = el.dataset.sec; SEC[k] = !SEC[k]; store.set(`ts.sec.${k}`, SEC[k] ? '1' : '0'); if (t) { renderAbout(t); renderRepos(t); } break; }
      case 'resume': if (t) await openTerm(t); break;
      case 'parked-toggle': S.parkedOpen = !S.parkedOpen; render(); break;
      case 'dismiss': S.banners.splice(+el.dataset.i, 1); renderBanners(); break;
      case 'reveal': await call('reveal', { taskId: t.id }); break;
      case 'done': if (t) doneDialog(t); break;
      case 'tab': S.tab[t.id] = el.dataset.tab; if (el.dataset.tab === 'chg') { view(t).files = null; S.chgFor = null; } render(); break;
      case 'close-term': e.stopPropagation(); closeTerm(t, el.dataset.tab); break;
      case 'new-term': await openTerm(t); break;
      case 'agent-resume': {
        // A fresh terminal (in the task's start folder, the workspace by default) that runs the
        // user's template for the agent's session (built in Rust: the page never composes it).
        if (!t || !t.resume) break;
        const info = await openTerm(t);
        await send(info.id, `${t.resume}\r`);
        break;
      }
      case 'term-in': await openTerm(t, el.dataset.repo); break;
      case 'copy-path': {
        await navigator.clipboard.writeText(el.dataset.v);
        el.title = 'Copied'; el.classList.add('copied'); setTimeout(() => el.classList.remove('copied'), 1200);
        break;
      }
      case 'ctrl-c': await send(S.tab[t.id], '\x03'); break;
      case 'focus': toggleFocus(); break;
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
      case 'reload-diff': view(t).files = null; renderChanges(t); syncBase(t, true); break;
      case 'copy-patch': await navigator.clipboard.writeText(view(t).raw); el.textContent = 'Copied'; break;
    }
  } catch (err) { fail(err); }
});

// ---------- shortcuts ----------

// Running means a program other than the shell is in the foreground: closing stops it.
const LIVE = new Set(['busy', 'running', 'input']);
const dialogOpen = () => $('dlg').open;

// Closes a terminal; asks first when a program is still running in it.
async function closeTerm(t, termId) {
  const x = t?.terms.find((y) => y.id === termId); if (!x) return;
  const go = async () => { await call('close_term', { termId }); await refresh(); };
  if (!LIVE.has(x.state)) return go();
  modal(`<div class="in"><h3>Close terminal ${x.n}?</h3><p class="small"><b>${esc(x.label)}</b> is ${esc(STATE_TXT[x.state])} in it. Closing the terminal stops it, and its scrollback is gone.</p>
    <div class="row"><button data-a="cancel">Keep it</button><button class="danger" data-a="go" id="ctGo">Close terminal</button></div></div>`, async (a, d) => {
    d.close();
    if (a === 'go') await go().catch(fail); else S.xt.get(termId)?.term.focus();
  });
  setTimeout(() => $('ctGo')?.focus(), 30);
}

// Park: asks first only when something is still running in the task's terminals.
async function parkDialog(t) {
  const go = async () => {
    await call('park', { taskId: t.id });
    await refresh(); // drops the closed terminals' views
  };
  const live = t.terms.filter((x) => LIVE.has(x.state));
  if (!live.length) return go();
  modal(`<div class="in"><h3>Park “${esc(t.title)}”?</h3><p class="small">Parking closes its terminals, which stops ${esc(live.map((x) => `${x.label} (terminal ${x.n})`).join(', '))}. Worktrees, branches and files stay as they are.</p>
    <div class="row"><button data-a="cancel">Keep working</button><button class="pri" data-a="go" id="pkGo">Park</button></div></div>`, async (a, d) => {
    d.close();
    if (a === 'go') await go().catch(fail);
  });
  setTimeout(() => $('pkGo')?.focus(), 30);
}

// Steps through the current task's tabs (Changes, then terminals), wrapping around.
function stepTab(dir) {
  const t = cur(); if (!t) return;
  const tabs = (t.repos.length ? ['chg'] : []).concat(t.terms.map((x) => x.id));
  if (!tabs.length) return;
  const i = tabs.indexOf(S.tab[t.id]);
  selectTab(t, tabs[(i + dir + tabs.length) % tabs.length]);
}
function selectTab(t, tab) {
  S.tab[t.id] = tab;
  if (tab === 'chg') { view(t).files = null; S.chgFor = null; }
  render();
  if (tab === 'chg') syncBase(t, false);
}
function stepTask(dir) {
  // List order: active tasks, then parked ones.
  const all = S.data?.tasks ?? [];
  const ts = all.filter((t) => !t.parked).concat(all.filter((t) => t.parked)); if (!ts.length) return;
  const i = ts.findIndex((t) => t.id === S.sel);
  S.sel = ts[(i + dir + ts.length) % ts.length].id; S.chgFor = null;
  render(); refreshRepos(); syncBase(cur(), false);
}

// One place for every shortcut, from the menu bar or the keyboard. While a dialog is open only
// the focus toggle works: the rest would act behind it.
async function shortcut(act) {
  if (dialogOpen() && act !== 'focus') return;
  const t = cur();
  switch (act) {
    case 'new-task': return newTaskDialog();
    case 'focus': return toggleFocus();
    case 'new-term': if (t) await openTerm(t); return;
    case 'close-term': if (t && S.tab[t.id] !== 'chg') await closeTerm(t, S.tab[t.id]); return;
    case 'changes': if (t?.repos.length) selectTab(t, 'chg'); return;
    case 'next-term': return stepTab(1);
    case 'prev-term': return stepTab(-1);
    case 'next-task': return stepTask(1);
    case 'prev-task': return stepTask(-1);
    default: {
      const n = /^term-(\d)$/.exec(act); if (!n || !t) return;
      const x = t.terms[+n[1] - 1]; if (x) selectTab(t, x.id);
    }
  }
}

// ---------- quitting ----------

// Quitting hangs up every terminal. Tasks, worktrees, branches and files all stay; what is lost is
// what runs in the terminals, so that is what the dialog lists. No terminals: quit at once.
async function quitRequested() {
  try { S.data = await call('state'); render(); } catch { /* show what we last knew */ }
  const tasks = (S.data?.tasks ?? []).map((t) => ({ t, terms: t.terms.filter((x) => x.state !== 'exited') })).filter((g) => g.terms.length);
  if (!tasks.length) return call('quit_app');
  const terms = tasks.flatMap((g) => g.terms);
  const live = terms.filter((x) => LIVE.has(x.state));
  const lines = tasks.map((g) => `${g.t.title}\n${g.terms.map((x) => `  ${x.n} ${x.label} · ${LIVE.has(x.state) ? STATE_TXT[x.state] : 'idle shell'}`).join('\n')}`);
  const head = live.length
    ? `${live.length} program${live.length === 1 ? ' is' : 's are'} still running and will be stopped`
    : `${terms.length} terminal${terms.length === 1 ? '' : 's'} will be closed`;
  const asking = live.some((x) => x.state === 'input') ? '<p class="small wa">Something is waiting for your input.</p>' : '';
  modal(`<div class="in"><h3>Quit Tasklanes?</h3><p class="small">${esc(head)}. Their sessions and scrollback can't be brought back.</p>${asking}
    <pre>${esc(lines.join('\n'))}</pre>
    <p class="small">Kept: every task, its worktrees, branches and files. Reopen Tasklanes and start new terminals with + (⌘T).</p>
    <div class="row"><button data-a="cancel" id="qCancel">Cancel</button><button class="danger" data-a="go">Quit${live.length ? ' and stop them' : ''}</button></div></div>`, (a, d) => {
    if (a === 'go') return call('quit_app');
    d.close();
  });
  setTimeout(() => $('qCancel')?.focus(), 30);
}

// ---------- polling ----------

async function refresh() {
  S.data = await call('state');
  dropGoneTerms();
  render();
}
let reposBusy = false;
// Worktrees a harness made itself on a task's branch join the task (see Engine::adopt_worktrees).
let adoptBusy = false;
async function adopt() {
  if (adoptBusy || !S.data?.workspace) return; adoptBusy = true;
  try { if (await call('adopt_worktrees')) await refresh(); } catch { /* next poll */ } finally { adoptBusy = false; }
}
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
window.TS = { S, call, refresh, refreshRepos, refreshSkills, refreshGuard, render, cur, ensureTerm, send, shortcut, quitRequested, gpuWatch };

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
  if (!T?.core) { document.body.textContent = 'This page runs inside the Tasklanes app.'; return; }
  try { S.data = await firstCall(); render(); } catch (e) { return fail(e); }
  // Only once the page can answer does Rust hold a quit back for it.
  await T.event.listen('menu', (e) => shortcut(e.payload).catch(fail));
  await T.event.listen('quit-requested', () => quitRequested().catch((e) => { fail(e); call('quit_app'); }));
  await call('quit_guard_ready');
  refreshRepos(); refreshSkills(); refreshGuard();
  setInterval(() => refresh().catch(fail), 2000);
  setInterval(refreshRepos, 4000);
  setInterval(adopt, 4000);
  setInterval(refreshSkills, 15000);
  setInterval(refreshGuard, 8000);
  const smoke = await call('smoke_mode').catch(() => null);
  if (smoke) { const sc = document.createElement('script'); sc.src = smoke === 'demo' ? 'demo.js' : 'smoke.js'; document.body.appendChild(sc); }
}
if (document.readyState === 'complete') boot(); else window.addEventListener('load', boot, { once: true });
}
