'use strict';
// Smoke test of the real app, loaded only in debug builds with TS_SMOKE set (see main.rs).
// It clicks through the page the way a person would, against the real Rust backend, terminals
// and git, and logs every step to the app's stderr. TS_SMOKE may name an existing folder for the
// folder-task case. Use a throwaway TS_HOME: it creates and finishes tasks.
(async () => {
  const { S, call, refresh, cur } = window.TS;
  const log = (m) => call('debug_log', { msg: `smoke: ${m}` });
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const q = (sel) => document.querySelector(sel);
  async function until(what, fn, ms = 15000) {
    const end = Date.now() + ms;
    for (;;) {
      let v; try { v = await fn(); } catch { v = null; }
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
      await sleep(100);
    }
  }
  const click = (sel) => { const el = q(sel); if (!el) throw new Error(`no element ${sel}`); el.click(); };
  const dlgText = () => q('#dlg')?.open ? q('#dlg').innerText : '';
  const screen = (termId) => {
    const x = S.xt.get(termId); if (!x) return '';
    const b = x.term.buffer.active; let out = '';
    for (let i = 0; i < b.length; i++) out += b.getLine(i).translateToString(true) + '\n';
    return out;
  };
  async function typeAndWait(termId, cmd, needle) {
    await call('term_input', { termId, data: `${cmd}\r` });
    return until(`"${needle}" in terminal`, () => screen(termId).split('\n').some((l) => l.includes(needle) && !l.includes(cmd)));
  }
  async function newTask(title, repoNames = []) {
    click('[data-act="new-task"]');
    await until('new task dialog', () => q('#nt'));
    q('#nt').value = title;
    for (const r of repoNames) q(`#dlg input[type=checkbox][value="${r}"]`).checked = true;
    q('#dlg form').requestSubmit();
    const t = await until(`task "${title}" with a terminal`, () => S.data?.tasks.find((x) => x.title === title && x.terms.length));
    await until('task selected', () => cur()?.id === t.id);
    return t;
  }
  async function finish(t, expectSecond, choose) {
    click('[data-act="done"]');
    await until('first confirm', () => dlgText().includes('Finish'));
    click('#dlg [data-a="go"]');
    if (expectSecond) {
      await until(`second ask (${expectSecond})`, () => dlgText().includes(expectSecond));
      if (choose) q(`#dlg input[name=lo][value="${choose}"]`).checked = true;
      click('#dlg [data-a="go"]');
    }
    const txt = await until('finished dialog', () => dlgText().includes('Task finished') && dlgText());
    click('#dlg [data-a="ok"]');
    await until('task gone', () => !S.data.tasks.some((x) => x.id === t.id));
    return txt;
  }
  let step = 0;
  const ok = (m) => log(`ok ${++step}: ${m}`);
  try {
    const where = (await call('smoke_mode')) || '';
    await until('first state', () => S.data);
    ok(`state: ${S.data.tasks.length} task(s), repos [${S.data.repos.map((r) => r.name).join(', ')}]`);

    // 1. A plain scratch task, its terminal, `ts` inside it, Done asking about a file.
    const t = await newTask('smoke plain');
    const term = t.terms[0].id;
    await until('terminal attached', () => S.xt.get(term)?.sub !== null && S.xt.get(term));
    await typeAndWait(term, 'echo smoke-$((6*7))', 'smoke-42');
    ok('terminal echoes through the IPC channel');
    await typeAndWait(term, 'ts status', 'no repos in this task');
    ok('`ts` is on PATH inside the terminal and finds its task');
    await typeAndWait(term, 'printf "\\303\\251t\\303\\251 \\342\\234\\223\\n"', 'été ✓');
    ok('unicode output renders');
    await call('term_input', { termId: term, data: 'sleep 5\r' });
    await until('tab shows sleep running', async () => { await refresh(); return cur().terms[0].label === 'sleep'; });
    ok('status follows the foreground program');
    await call('term_input', { termId: term, data: '\x03' });
    await typeAndWait(term, 'echo note > note.txt && echo wrote-it', 'wrote-it');
    const done1 = await finish(t, 'outside git', 'archive');
    if (!done1.includes('files moved to')) throw new Error(`expected archive, got: ${done1}`);
    ok('Done asked about note.txt and archived it');

    // 2. A second terminal tab, closing one, Ctrl-C button.
    const t2 = await newTask('smoke tabs');
    click('[data-act="new-term"]');
    await until('two terminals', async () => { await refresh(); return cur().terms.length === 2; });
    const second = cur().terms[1];
    await until('second tab attached', () => S.xt.get(second.id));
    await call('term_input', { termId: second.id, data: 'sleep 30\r' });
    await until('second tab running', async () => { await refresh(); return cur().terms[1].label === 'sleep'; });
    click('[data-act="ctrl-c"]');
    await until('Ctrl-C button stops it', async () => { await refresh(); return cur().terms[1].state === 'idle'; });
    click(`[data-act="close-term"][data-tab="${second.id}"]`);
    await until('tab closed', async () => { await refresh(); return cur().terms.length === 1; });
    await finish(t2, null);
    ok('tabs: open, Ctrl-C, close; an empty scratch task finishes without a second question');

    // 3. A code task: worktree, Changes tab, repos panel, Done with unpushed work.
    if (S.data.repos.length) {
      const repo = S.data.repos[0].name;
      const t3 = await newTask('smoke code', [repo]);
      const term3 = t3.terms[0].id;
      await until('terminal attached', () => S.xt.get(term3));
      await typeAndWait(term3, `cd ${repo} && echo hello > smoke.txt && git add smoke.txt && git commit -qm smoke && echo wip >> README.md && echo committed-it`, 'committed-it');
      await window.TS.refreshRepos();
      await until('repos panel shows the work', () => q('#repos').innerText.includes('1 uncommitted') && q('#repos').innerText.includes('1 unpushed'));
      ok('repos panel: 1 uncommitted, 1 unpushed');
      click('[data-act="tab"][data-tab="chg"]');
      await until('Changes lists both files', () => q('#chg').innerText.includes('smoke.txt') && q('#chg').innerText.includes('README.md'));
      click('#chg [data-act="v-split"][data-v="s"]');
      await until('split view', () => q('#chg .diff table td.add'));
      ok('Changes tab: files and split diff from git');
      const done3 = await finish(t3, 'Not everything is pushed');
      if (!done3.includes('uncommitted work saved at refs/tasks/') || !done3.includes('branch kept')) throw new Error(`unexpected: ${done3}`);
      ok('Done warned about unpushed work; Remove anyway kept the branch and saved the rest');
    } else {
      ok('no repos attached: code-task steps skipped');
    }

    // 4. A task in an existing folder: Done never removes it.
    if (where.startsWith('/')) {
      const r = await call('create_task', { title: 'smoke folder', repos: [], folder: where });
      await refresh(); S.sel = r.task.id; window.TS.render();
      const done4 = await finish(r.task, null);
      if (!done4.includes('your folder stays')) throw new Error(`unexpected: ${done4}`);
      ok('a folder task finishes and leaves the folder');
    }
    log(`PASS (${step} steps)`);
  } catch (e) {
    log(`FAIL after step ${step}: ${e.message}`);
  }
})();
