'use strict';
// The demo video's script (scripts/demo-app.sh films it). Loaded only when TL_SMOKE=demo, in a
// debug build or a release build with the `demo` feature. It drives the real page the way a
// person would, paced for watching, with a drawn pointer (a recording shows no real one) and a
// caption for each keyboard shortcut. The agent and dev server are stand-ins (scripts/demo/).
(async () => {
  const { S, call, refresh, cur, shortcut } = window.TS;
  const log = (m) => call('debug_log', { msg: `demo: ${m}` });
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const q = (sel) => document.querySelector(sel);
  async function until(what, fn, ms = 30000, every = 100) {
    const end = Date.now() + ms;
    for (;;) {
      let v; try { v = await fn(); } catch { v = null; }
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
      await sleep(every);
    }
  }
  const screen = (termId) => {
    const b = S.xt.get(termId)?.term.buffer.active; if (!b) return '';
    let out = '';
    for (let i = 0; i < b.length; i++) out += b.getLine(i).translateToString(true) + '\n';
    return out;
  };

  // ---- the drawn pointer ----
  const ptr = document.createElement('div');
  ptr.innerHTML = '<svg width="22" height="26" viewBox="0 0 22 26"><path d="M2 2 L2 21 L7 16.5 L10.5 24 L14 22.5 L10.5 15 L17.5 15 Z" fill="#111" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg><i></i>';
  Object.assign(ptr.style, { position: 'fixed', left: '0', top: '0', zIndex: '2147483647', pointerEvents: 'none', transform: 'translate(640px, 420px)', transition: 'transform 650ms cubic-bezier(.3,.7,.2,1)', filter: 'drop-shadow(0 1px 2px rgba(0,0,0,.35))' });
  const ring = ptr.querySelector('i');
  Object.assign(ring.style, { position: 'absolute', left: '-14px', top: '-14px', width: '30px', height: '30px', borderRadius: '50%', background: 'rgba(124, 92, 255, .35)', transform: 'scale(0)', transition: 'transform 220ms ease-out, opacity 320ms ease-out', opacity: '0' });
  // A modal dialog sits in the browser's top layer, above any z-index: the pointer moves into it.
  const host = () => (q('#dlg').open ? q('#dlg') : document.body);
  const place = () => { if (ptr.parentNode !== host()) host().appendChild(ptr); };
  place();
  async function point(sel) {
    const el = typeof sel === 'string' ? await until(`element ${sel}`, () => q(sel)) : sel;
    place();
    const r = el.getBoundingClientRect();
    ptr.style.transform = `translate(${Math.round(r.left + Math.min(r.width / 2, 60))}px, ${Math.round(r.top + r.height / 2)}px)`;
    await sleep(700);
    return el;
  }
  // show: the press is drawn but not made (for buttons that open a native window).
  async function click(sel, show = false) {
    const el = await point(sel);
    ring.style.transition = 'none'; ring.style.transform = 'scale(.3)'; ring.style.opacity = '1';
    void ring.offsetWidth;
    ring.style.transition = ''; ring.style.transform = 'scale(1.4)'; ring.style.opacity = '0';
    await sleep(160);
    // The page redraws lists on every poll: click what's there now, not the node pointed at.
    if (!show) (typeof sel === 'string' ? q(sel) ?? el : el).click();
    await sleep(250);
    place();
  }

  // ---- captions for keyboard shortcuts ----
  const cap = document.createElement('div');
  Object.assign(cap.style, { position: 'fixed', left: '50%', bottom: '28px', transform: 'translateX(-50%) translateY(12px)', opacity: '0', transition: 'all 220ms ease', zIndex: '2147483646', pointerEvents: 'none', background: 'rgba(20,20,24,.92)', color: '#fff', font: '600 15px -apple-system, system-ui, sans-serif', padding: '10px 16px', borderRadius: '10px', boxShadow: '0 6px 24px rgba(0,0,0,.35)', display: 'flex', gap: '10px', alignItems: 'center' });
  document.body.appendChild(cap);
  async function key(keys, what, ms = 1600) {
    cap.innerHTML = `<kbd style="font:inherit;background:#3a3a42;border-radius:6px;padding:2px 8px">${keys}</kbd><span style="font-weight:500">${what}</span>`;
    cap.style.opacity = '1'; cap.style.transform = 'translateX(-50%)';
    setTimeout(() => { cap.style.opacity = '0'; cap.style.transform = 'translateX(-50%) translateY(12px)'; }, ms);
    await sleep(450);
  }

  // ---- typing, as a person would ----
  async function typeInto(sel, text) {
    const el = await until(sel, () => q(sel));
    el.focus();
    for (const ch of text) { el.value += ch; el.dispatchEvent(new Event('input', { bubbles: true })); await sleep(38 + Math.random() * 40); }
    await sleep(250);
  }
  async function typeTerm(termId, text) {
    S.xt.get(termId)?.term.focus();
    for (const ch of text) { await call('term_input', { termId, data: ch }); await sleep(85 + Math.random() * 50); }
    await sleep(220);
    await call('term_input', { termId, data: '\r' });
  }
  const prompt = (termId) => until('shell prompt', () => /% *$/m.test(screen(termId)));

  async function newTask(title, description) {
    await click('[data-act="new-task"]');
    await typeInto('#nt', title);
    await point('#ntDesc');
    await typeInto('#ntDesc', description);
    await click('#ntGo');
    const t = await until(`task "${title}"`, () => S.data?.tasks.find((x) => x.title === title && x.terms.length));
    await until('task selected', () => cur()?.id === t.id);
    const term = t.terms[0].id;
    await until('terminal attached', () => S.xt.get(term)?.sub != null);
    await prompt(term);
    return { t, term };
  }
  const task = (id) => S.data.tasks.find((x) => x.id === id);
  const WORKSPACE = '/Users/Shared/tasklanes-demo/code'; // made by scripts/demo-app.sh

  try {
    await until('first state', () => S.data);
    log('ready');
    await sleep(5000); // time to start a screen recorder

    // 0. The workspace: the folder holding your clones. The native folder picker is its own
    //    window, which the recording can't show, so a caption stands in for it.
    await click('#wsBtn', true);
    await key('Choose workspace…', 'the folder that holds your git clones');
    await call('init_workspace', { path: WORKSPACE });
    await refresh();
    await sleep(600);
    await point('#meta');
    await sleep(2200);

    // 1. A task, and an agent working on it in its own worktree.
    const a = await newTask('Fix flaky date picker', "Shows yesterday's date for users west of UTC.");
    await sleep(500);
    // The stand-in is called "agent", not after a real tool: its output is scripted.
    key('claude, codex, kiro-cli…', 'any agent CLI runs here (a scripted stand-in in this demo)', 3600);
    await sleep(300);
    await typeTerm(a.term, 'agent');
    await until('web added to the task', async () => { await refresh(); return task(a.t.id).repos.includes('web'); });
    await sleep(2200);

    // 2. A second task in parallel: another agent, and a dev server in a second terminal.
    const b = await newTask('Rate-limit the public API', 'Per API key: 600 requests a minute, then 429.');
    await sleep(500);
    // The agent adds the repo it needs; Task details picks it up on its own.
    await typeTerm(b.term, 'agent');
    await until('api in the task', async () => { await refresh(); return task(b.t.id).repos.includes('api'); });
    await sleep(3200);
    await key('⌘T', 'New terminal in this task');
    await shortcut('new-term');
    const dev = await until('second terminal', async () => { await refresh(); const x = cur().terms[1]; return x && S.xt.get(x.id)?.sub != null && x.id; });
    await prompt(dev);
    await typeTerm(dev, 'dev');
    await sleep(2600);
    await key('⌘1', 'Back to the first terminal');
    await shortcut('term-1');
    await sleep(2200);

    // 3. The first task needs an answer: its dot says so. Review its changes first.
    await until('first task waiting for input', async () => { await refresh(); return task(a.t.id).terms.some((x) => x.state === 'input'); });
    await point(`.card[data-id="${a.t.id}"]`);
    await sleep(500);
    await click(`.card[data-id="${a.t.id}"]`);
    await sleep(1200);
    // The agent's own summary of where the task stands, with its time.
    await click('#secAbout');
    await until('the summary', () => q('#about .sum'));
    await sleep(3200);
    await click('#secAbout');
    await sleep(500);
    await click('[data-act="tab"][data-tab="chg"]');
    await until('the diff', () => q('#chg .diff table'));
    await sleep(700);
    // The edited file, not the new test: split view then shows the fix before and after.
    await click('#chg .file[data-v="web:src/DatePicker.tsx"]');
    await sleep(900);
    await click('#chg [data-act="v-split"][data-v="s"]');
    {
      // Both sides must be in view: the new side's cells end inside the diff pane.
      const pane = q('#chg .diff').getBoundingClientRect();
      const right = Math.max(...[...document.querySelectorAll('#chg .diff table.split tr td:last-child')].map((td) => td.getBoundingClientRect().right));
      log(`split view: new side ends at ${Math.round(right)}, pane at ${Math.round(pane.right)}${right <= pane.right + 1 ? ' (in view)' : ' (CUT OFF)'}`);
    }
    await sleep(3800);
    await click(`[data-act="tab"][data-tab="${a.term}"]`);
    await sleep(700);
    await typeTerm(a.term, 'y');
    await until('pushed', () => screen(a.term).includes('Ready for review'));
    await sleep(1600);

    // 4. Done: everything is pushed, so it just tidies up.
    await click('[data-act="done"]');
    await sleep(900);
    await click('#dlg [data-a="go"]');
    await until('finished', () => q('#dlg').open && q('#dlg').innerText.includes('Task finished'));
    await sleep(2600);
    await click('#dlg [data-a="ok"]');
    await sleep(1200);
    await point(`.card[data-id="${b.t.id}"]`);
    await sleep(2500);
    // Park the pointer, and hold the last frame long enough to stop a screen recorder.
    ptr.style.opacity = '0'; ptr.style.transition = 'opacity 400ms';
    await sleep(5000);
    log('end');
  } catch (e) {
    log(`FAIL: ${e.message}; selected ${cur()?.title}; tabs ${[...document.querySelectorAll('#tabs [data-tab]')].map((x) => x.dataset.tab.slice(0, 8)).join(',')}; tasks ${JSON.stringify(S.data?.tasks.map((t) => [t.title, t.terms.map((x) => [x.id.slice(0, 8), x.label, x.state])]))}`);
  }
})();
