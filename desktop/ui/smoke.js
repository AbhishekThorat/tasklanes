'use strict';
// Smoke test of the real app, loaded only in debug builds with TL_SMOKE set (see main.rs).
// It clicks through the page the way a person would, against the real Rust backend, terminals
// and git, and logs every step to the app's stderr. TL_SMOKE may name an existing folder for the
// folder-task case. Use a throwaway TL_HOME: it creates and finishes tasks.
(async () => {
  const { S, call, refresh, cur } = window.TS;
  const log = (m) => call('debug_log', { msg: `smoke: ${m}` });
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const q = (sel) => document.querySelector(sel);
  async function until(what, fn, ms = 15000, every = 100) {
    const end = Date.now() + ms;
    for (;;) {
      let v; try { v = await fn(); } catch { v = null; }
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
      await sleep(every);
    }
  }
  const click = (sel) => { const el = q(sel); if (!el) throw new Error(`no element ${sel}`); el.click(); };
  const dlgText = () => q('#dlg')?.open ? q('#dlg').innerText : '';
  const screen = (termId) => {
    const x = S.xt.get(termId); if (!x) return '';
    const b = x.term.buffer.active; let out = '';
    // Wrapped rows joined into logical lines: a long typed command must not look like output.
    for (let i = 0; i < b.length; i++) {
      const l = b.getLine(i);
      out += (i && !l.isWrapped ? '\n' : '') + l.translateToString(true);
    }
    return out + '\n';
  };
  const tail = (termId, n = 6) => {
    const x = S.xt.get(termId); if (!x) return [];
    // The n logical lines ending at the cursor (wrapped rows joined), not the screen's last rows,
    // which are blank while a fresh terminal's cursor is near the top.
    const b = x.term.buffer.active; const out = [];
    for (let i = 0; i <= b.baseY + b.cursorY; i++) {
      const l = b.getLine(i); if (!l) continue;
      const s = l.translateToString(true);
      if (l.isWrapped && out.length) out[out.length - 1] += s; else out.push(s);
    }
    return out.slice(-n);
  };
  async function typeAndWait(termId, cmd, needle) {
    // A trailing `echo <needle>` is typed as `echo 'n''eedle'`: zsh wraps long input itself (rows
    // not marked as wrapped), and a wrapped tail like "… echo ready-5" must not count as output.
    const tailEcho = `echo ${needle}`;
    if (cmd.endsWith(tailEcho)) cmd = `${cmd.slice(0, -tailEcho.length)}echo '${needle.slice(0, 1)}''${needle.slice(1)}'`;
    if (cmd.includes(needle)) throw new Error(`typeAndWait: the command itself contains "${needle}"`);
    await call('term_input', { termId, data: `${cmd}\r` });
    return until(`"${needle}" in terminal`, () => screen(termId).split('\n').some((l) => l.includes(needle) && !l.includes(cmd)));
  }
  // The shown terminal's text as drawn: bright pixels read back from its WebGL canvas right after
  // a full redraw, or, on the DOM fallback, the rows' text.
  async function drawnText(termId, marker) {
    const x = S.xt.get(termId);
    if (!x.gl) {
      if (!x.renderer.startsWith('dom (')) throw new Error(`shown terminal has no renderer: ${x.renderer}`);
      return x.el.querySelector('.xterm-rows')?.textContent.includes(marker) ? 1e9 : 0;
    }
    const g = x.gl._renderer._gl;
    return new Promise((resolve) => {
      const sub = x.term.onRender(() => {
        sub.dispose();
        const px = new Uint8Array(g.drawingBufferWidth * g.drawingBufferHeight * 4);
        g.readPixels(0, 0, g.drawingBufferWidth, g.drawingBufferHeight, g.RGBA, g.UNSIGNED_BYTE, px);
        let n = 0; for (let i = 0; i < px.length; i += 4) if (px[i] > 150 && px[i + 1] > 150) n++;
        resolve(n);
      });
      x.term.refresh(0, x.term.rows - 1);
    });
  }
  // A lost WebGL context, or a GPU process restart that blanks canvases, must leave every terminal
  // drawing its text again once shown, without a restart.
  async function gpuRecovery(t, a, b) {
    const tab = (id) => { click(`[data-act="tab"][data-tab="${id}"]`); return until('tab shown', () => !S.xt.get(id).el.hidden && S.xt.get(id).gl); };
    for (const id of [a, b]) {
      await tab(id);
      await typeAndWait(id, `clear; for i in 1 2 3 4 5 6 7 8; do echo "gpu-text-$i ######## @@@@@@@@ WWWWWWWW"; done; echo gpu-filled`, 'gpu-filled');
    }
    if (S.xt.get(a).gl) throw new Error('a hidden terminal still holds a WebGL context');
    const base = await drawnText(b, 'gpu-text-8');
    if (base < 500) throw new Error(`baseline has too few text pixels to judge (${base})`);
    // The measure must see the bug: blank the glyph atlas as a GPU process restart does and
    // upload it again; the text goes (backgrounds and cursor stay). A fresh addon brings it back.
    for (const p of S.xt.get(b).gl._renderer._charAtlas.pages) { p.canvas.getContext('2d').clearRect(0, 0, p.canvas.width, p.canvas.height); p.version++; }
    const blank = await drawnText(b, 'gpu-text-8');
    if (blank > base * 0.2) throw new Error(`text pixels stayed with a blank atlas (${blank} of ${base}): the check can't tell`);
    await tab(a); await tab(b);
    const recovered = async (id, old, what) => {
      await until(`${what}: fresh renderer`, () => S.xt.get(id).gl !== old && (S.xt.get(id).gl || S.xt.get(id).renderer.startsWith('dom (')));
      await sleep(300);
      const n = await drawnText(id, 'gpu-text-8');
      if (n < base * 0.8) throw new Error(`${what}: text not drawn (${n} text pixels, ${base} before)`);
      return `${n}`;
    };
    // Visible tab: its context is lost while shown.
    let old = S.xt.get(b).gl;
    old._renderer._gl.getExtension('WEBGL_lose_context').loseContext();
    const r1 = await recovered(b, old, 'shown terminal after context loss');
    // Hidden tab: lose the context, then hide the tab before it recovers; show it later.
    old = S.xt.get(b).gl;
    old._renderer._gl.getExtension('WEBGL_lose_context').loseContext();
    await tab(a);
    await tab(b);
    const r2 = await recovered(b, old, 'terminal hidden during the loss');
    // The GPU process restart: no event, the context says it's fine, canvases come back blank.
    old = S.xt.get(b).gl;
    const resets = window.TS.gpuWatch.resets;
    window.TS.gpuWatch.wipe(); window.TS.gpuWatch.check();
    if (window.TS.gpuWatch.resets !== resets + 1) throw new Error('a blanked canvas was not noticed');
    const r3 = await recovered(b, old, 'shown terminal after a GPU reset');
    await tab(a);
    const r4 = await drawnText(a, 'gpu-text-8');
    if (r4 < base * 0.8) throw new Error(`other tab after the reset: ${r4} text pixels, ${base} before`);
    ok(`GPU loss: terminals redraw their text (${base} text pixels before, ${blank} with a blanked atlas; after loss shown ${r1}, hidden ${r2}, GPU reset ${r3}, other tab ${r4})`);
  }
  async function newTask(title, description = '') {
    click('[data-act="new-task"]');
    await until('new task dialog', () => q('#nt'));
    q('#nt').value = title;
    q('#ntDesc').value = description;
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

    // 0. The stylesheet applies in this WebKit (a colour function it lacked once left dialogs
    //    and buttons with no background or border).
    click('[data-act="new-task"]');
    await until('new task dialog', () => q('#nt'));
    const dcs = getComputedStyle(q('#dlg'));
    const bcs = getComputedStyle(q('#dlg [data-a="cancel"]'));
    const clear = (c) => !c || c === 'transparent' || /rgba\(.*,\s*0\)$/.test(c);
    if (clear(dcs.backgroundColor) || clear(bcs.backgroundColor) || bcs.borderTopWidth === '0px' || clear(bcs.borderTopColor)) {
      throw new Error(`styles missing: dialog bg ${dcs.backgroundColor}, button bg ${bcs.backgroundColor}, border ${bcs.borderTopWidth} ${bcs.borderTopColor}`);
    }
    click('#dlg [data-a="cancel"]');
    await until('dialog closed', () => !q('#dlg').open);
    ok(`styles apply (dialog ${dcs.backgroundColor}, button border ${bcs.borderTopColor})`);

    // 1. A plain scratch task, its terminal, `tl` inside it, Done asking about a file.
    const t = await newTask('smoke plain', 'First line of the brief\nsecond line');
    const term = t.terms[0].id;
    await until('task details show the description', () => q('#about .desc')?.textContent === 'First line of the brief\nsecond line');
    await until('terminal attached', () => S.xt.get(term)?.sub !== null && S.xt.get(term));
    await typeAndWait(term, 'echo smoke-$((6*7))', 'smoke-42');
    ok('terminal echoes through the IPC channel');
    // Speed: a 1.3 MB burst (seq), then round trips of single keystrokes through the shell.
    let t0 = performance.now();
    await call('term_input', { termId: term, data: 'seq 1 200000; echo burst-$((1+1))\r' });
    await until('burst done', () => tail(term, 40).some((l) => l.trim() === 'burst-2'), 60000, 5);
    const burst = Math.round(performance.now() - t0);
    const echoes = [];
    for (let i = 0; i < 15; i++) {
      const mark = `k${i}q`;
      t0 = performance.now();
      await call('term_input', { termId: term, data: mark });
      await until('keystroke echo', () => tail(term, 40).some((l) => l.includes(mark)), 5000, 2);
      echoes.push(performance.now() - t0);
      await call('term_input', { termId: term, data: '\x15' }); // clear the line
    }
    echoes.sort((a, b) => a - b);
    log(`perf: 1.3 MB burst ${burst} ms; keystroke echo median ${Math.round(echoes[7])} ms, worst ${Math.round(echoes[14])} ms; renderer ${S.xt.get(term).renderer ?? 'dom'}`);
    await typeAndWait(term, 'clear; echo cleared-ok', 'cleared-ok');

    // Task details shows for every task, repos or not; focus mode gives the terminal the whole window.
    if (getComputedStyle(q('.right')).display === 'none') throw new Error('task details hidden for a task without repos');
    if (!/open · .* working/.test(q('#about').textContent)) throw new Error(`task details lack the time: ${q('#about').textContent}`);
    const xt = S.xt.get(term).term;
    const want = S.xt.get(term).fit.proposeDimensions();
    if (!want || Math.abs(xt.cols - want.cols) > 1 || Math.abs(xt.rows - want.rows) > 1) throw new Error(`terminal not fitted to its pane: ${xt.cols}x${xt.rows}, fits ${want?.cols}x${want?.rows}`);
    const before = { cols: xt.cols, rows: xt.rows };
    click('[data-act="focus"]');
    await until('terminal grows in focus mode', () => xt.cols > before.cols + 20 && xt.rows >= before.rows);
    const big = { cols: xt.cols, rows: xt.rows };
    click('[data-act="focus"]');
    await until('terminal back to normal', () => Math.abs(xt.cols - before.cols) <= 2, 3000).catch((e) => {
      const host = q('#termhost').getBoundingClientRect(), center = q('.center').getBoundingClientRect();
      throw new Error(`${e.message}: before ${before.cols}x${before.rows}, focus ${big.cols}, now ${xt.cols}x${xt.rows}; host ${Math.round(host.width)}, center ${Math.round(center.width)}, app.focus=${q('#app').classList.contains('focus')}, main cols '${getComputedStyle(q('#main')).gridTemplateColumns}'`);
    });
    ok(`room: task details on a plain task; terminal ${before.cols}x${before.rows}, focus mode ${big.cols}x${big.rows}`);
    await typeAndWait(term, 'tl status', 'no repos in this task');
    if (S.data.workspace) {
      await typeAndWait(term, 'echo "at=$(pwd)"', `at=${S.data.workspace}`);
      if (!q('#about').textContent.includes('terminals')) throw new Error('task details do not say where terminals start');
      await typeAndWait(term, 'tl info | head -3', 'First line of the brief');
      ok('a task is a title and a description; its terminal starts in the workspace root; tl info shows the brief');
    }
    ok('`tl` is on PATH inside the terminal and finds its task');
    await typeAndWait(term, 'printf "\\303\\251t\\303\\251 \\342\\234\\223\\n"', 'été ✓');
    ok('unicode output renders');
    await call('term_input', { termId: term, data: 'sleep 5\r' });
    await until('tab shows sleep running', async () => { await refresh(); return cur().terms[0].label === 'sleep'; });
    ok('status follows the foreground program');
    await call('term_input', { termId: term, data: '\x03' });
    await typeAndWait(term, `echo note > '${cur().folder}/note.txt' && echo wrote-it`, 'wrote-it');
    const done1 = await finish(t, 'outside git', 'archive');
    if (!done1.includes('files moved to')) throw new Error(`expected archive, got: ${done1}`);
    ok('Done asked about note.txt and archived it');

    // 2. A second terminal tab (⌃T), closing one, Ctrl-C button, the quit and close guards.
    const t2 = await newTask('smoke tabs');
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 't', code: 'KeyT', ctrlKey: true, bubbles: true }));
    await until('⌃T opens a second terminal', async () => { await refresh(); return cur().terms.length === 2; });
    const second = cur().terms[1];
    await until('second tab attached', () => S.xt.get(second.id));
    await call('term_input', { termId: second.id, data: 'sleep 30\r' });
    await until('second tab running', async () => { await refresh(); return cur().terms[1].label === 'sleep'; });
    if (S.tab[t2.id] !== second.id) throw new Error('the new terminal is not the current tab');
    await window.TS.shortcut('close-term');
    await until('⌘W asks before stopping sleep', () => dlgText().includes('Close terminal') && dlgText().includes('sleep'));
    click('#dlg [data-a="cancel"]');
    await until('dialog closed', () => !q('#dlg').open);
    if (cur().terms.length !== 2) throw new Error('Keep it closed the terminal anyway');
    await window.TS.quitRequested();
    await until('quit names what would stop', () => dlgText().includes('Quit Tasklanes?') && dlgText().includes('sleep') && dlgText().includes('smoke tabs'));
    click('#dlg [data-a="cancel"]');
    await until('quit cancelled', () => !q('#dlg').open);
    ok('⌃T opens a terminal; ⌘W and quitting both name the running program and can be cancelled');
    click('[data-act="ctrl-c"]');
    await until('Ctrl-C button stops it', async () => { await refresh(); return cur().terms[1].state === 'idle'; });
    await gpuRecovery(t2, cur().terms[0].id, second.id);
    click(`[data-act="close-term"][data-tab="${second.id}"]`);
    await until('tab closed', async () => { await refresh(); return cur().terms.length === 1; });
    await finish(t2, null);
    ok('tabs: open, Ctrl-C, close; an empty scratch task finishes without a second question');

    // 3. A code task: worktree, Changes tab, repos panel, Done with unpushed work.
    if (S.data.repos.length) {
      const repo = S.data.repos[0].name;
      const t3 = await newTask('smoke code');
      const term3 = t3.terms[0].id;
      await until('terminal attached', () => S.xt.get(term3));
      await typeAndWait(term3, `cd "$(tl add-repo ${repo})" && echo hello > smoke.txt && git add smoke.txt && git commit -qm smoke && echo wip >> README.md && echo committed-it`, 'committed-it');
      await until('the repo added from the terminal shows in the app', async () => { await refresh(); return cur().repos.includes(repo) && q('#repos').innerText.includes(repo); });
      ok(`tl add-repo from the terminal: ${repo} worktree in the task, it shows in Task details`);
      await window.TS.refreshRepos();
      await until('repos panel shows the work', () => q('#repos').innerText.includes('1 uncommitted') && q('#repos').innerText.includes('1 unpushed'));
      ok('repos panel: 1 uncommitted, 1 unpushed');
      click('[data-act="tab"][data-tab="chg"]');
      await until('Changes lists both files', () => q('#chg').innerText.includes('smoke.txt') && q('#chg').innerText.includes('README.md'));
      click('#chg [data-act="v-split"][data-v="s"]');
      await until('split view', () => q('#chg .diff table td.add'));
      // What the pointer would hit, not a scripted click: nothing may cover the diff.
      const hits = (sel) => { const el = q(sel), r = el.getBoundingClientRect(); const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return el === top || el.contains(top); };
      for (const sel of ['#chg .file:not(.on)', '#chg [data-act="v-mode"][data-v="committed"]', '#chg .diff']) {
        if (q(sel) && !hits(sel)) throw new Error(`${sel} is covered: the pointer lands on ${document.elementFromPoint(q(sel).getBoundingClientRect().left + 5, q(sel).getBoundingClientRect().top + 5)?.outerHTML.slice(0, 120)}`);
      }
      ok('Changes tab: files and split diff from git; files, toggles and diff are reachable by the pointer');
      const done3 = await finish(t3, 'Not everything is pushed');
      if (!done3.includes('uncommitted work saved at refs/tasks/') || !done3.includes('branch kept')) throw new Error(`unexpected: ${done3}`);
      ok('Done warned about unpushed work; Remove anyway kept the branch and saved the rest');
    } else {
      ok('no repos attached: code-task steps skipped');
    }

    // 5. Cancel: one confirm naming what goes and what's lost; then everything the task made is gone.
    if (S.data.repos.length) {
      const repo = S.data.repos[0].name, ws = S.data.workspace;
      const t5 = await newTask('smoke cancel', 'throw away');
      const term5 = t5.terms[0].id;
      await until('terminal attached', () => S.xt.get(term5));
      await typeAndWait(term5, `cd "$(tl add-repo ${repo})" && echo x > lost.txt && git add -A && git commit -qm lost && echo y > wip.txt && echo ready-5`, 'ready-5');
      await refresh();
      const branch = cur().branch, folder = cur().folder;
      click('[data-act="cancel-task"]');
      await until('cancel confirm', () => dlgText().includes('This work will be lost') && dlgText().includes(`${repo}: worktree, and local branch ${branch}`))
        .catch((e) => { throw new Error(`${e.message}; dialog: ${JSON.stringify(dlgText())}; terminal: ${JSON.stringify(tail(term5, 8))}`); });
      click('#dlg [data-a="go"]');
      const txt = await until('cancelled', () => dlgText().includes('Task cancelled') && dlgText());
      if (!txt.includes(`deleted branch ${repo}: ${branch}`)) throw new Error(`unexpected: ${txt}`);
      click('#dlg [data-a="ok"]');
      await until('task gone', () => !S.data.tasks.some((x) => x.id === t5.id));
      const t6 = await newTask('smoke check');
      const term6 = t6.terms[0].id;
      await until('terminal attached', () => S.xt.get(term6));
      await typeAndWait(term6, `echo "left=$(git -C '${ws}/${repo}' branch --list '${branch}' | wc -l | tr -d ' ')$(test -e '${folder}' && echo -folder)"`, 'left=0');
      ok('Cancel task: confirm listed the worktree, branch and lost work; afterwards none of it is left');

      // 6. Skills: the built-in is listed; click and drop both type a line at the prompt.
      await until('skills listed', () => S.skills.some((k) => k.builtin && k.name === 'tasklanes') && q('#skills .skill.builtin'));
      click('#skills .skill.builtin');
      await until('skill line typed (click)', () => tail(term6, 3).some((l) => l.includes('Read and follow the skill in') && l.includes('tasklanes/SKILL.md')));
      await call('term_input', { termId: term6, data: '\x15' });
      // Drag with the pointer onto the terminal, as a person would.
      {
        const src = q('#skills .skill.builtin').getBoundingClientRect();
        const dst = q('#termhost').getBoundingClientRect();
        const at = (type, x, y) => document.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, button: 0, bubbles: true }));
        const sx = src.left + 10, sy = src.top + 10, dx = dst.left + dst.width / 2, dy = dst.top + dst.height / 2;
        q('#skills .skill.builtin').dispatchEvent(new PointerEvent('pointerdown', { clientX: sx, clientY: sy, button: 0, bubbles: true }));
        at('pointermove', sx + 40, sy); at('pointermove', dx, dy);
        if (!q('#termhost').classList.contains('drop')) throw new Error('no drop highlight while dragging a skill over the terminal');
        at('pointerup', dx, dy);
        await until('skill line typed (drag)', () => tail(term6, 3).some((l) => l.includes('Read and follow the skill in')), 5000);
        await call('term_input', { termId: term6, data: '\x15' });
      }
      // A file dropped from Finder arrives as Tauri's drag-drop event: its path is typed, escaped.
      {
        const r = q('#termhost').getBoundingClientRect();
        const position = { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) };
        const path = '/tmp/Screen Shot (1).png';
        await window.__TAURI__.event.emit('tauri://drag-enter', { paths: [path], position });
        await window.__TAURI__.event.emit('tauri://drag-drop', { paths: [path], position });
        await until('dropped file path typed', () => tail(term6, 3).some((l) => l.includes('/tmp/Screen\\ Shot\\ \\(1\\).png')), 5000);
        await call('term_input', { termId: term6, data: '\x15' });
      }
      const dropped = 'dragging it types it too; a dropped file types its escaped path';
      ok(`skills: built-in listed; click types the line without Enter; ${dropped}`);

      // 7. The guard: an edit in a main clone shows a warning while tasks exist.
      await typeAndWait(term6, `echo oops >> '${ws}/${repo}/README.md' && echo edited`, 'edited');
      await window.TS.refreshGuard();
      await until('guard warning', () => !q('#guard').hidden && q('#guard').textContent.includes(`${repo} (1)`));
      await typeAndWait(term6, `git -C '${ws}/${repo}' checkout -q README.md && echo restored`, 'restored');
      await window.TS.refreshGuard();
      await until('guard clears', () => q('#guard').hidden);
      ok('guard: a main-clone edit is flagged, and the flag clears once the clone is clean');

      // 8. Work in a folder: new terminals of the task start there; reset goes back.
      if (where.startsWith('/')) {
        await call('set_task_cwd', { taskId: t6.id, path: where });
        await refresh();
        await until('task details say your folder', () => q('#about').textContent.includes('(your folder)') && q('[data-act="cwd-reset"]'));
        click('[data-act="new-term"]');
        await until('second terminal', async () => { await refresh(); return cur().terms.length === 2; });
        const t8 = cur().terms[1].id;
        await until('attached', () => S.xt.get(t8));
        await typeAndWait(t8, 'echo "at=$(pwd)"', `at=${where}`);
        click('[data-act="cwd-reset"]');
        await until('reset', () => q('[data-act="cwd-pick"]'));
        ok('work in a folder: new terminals start there; reset returns to the workspace');
      }
      click('[data-act="cancel-task"]');
      await until('cancel confirm', () => dlgText().includes('Cancel “smoke check”'));
      if (where.startsWith('/') && !dlgText().includes('Never touched')) throw new Error('confirm does not say what is kept');
      click('#dlg [data-a="go"]');
      await until('cancelled', () => dlgText().includes('Task cancelled'));
      click('#dlg [data-a="ok"]');
    }

    // 4. A task in an existing folder: Done never removes it.
    if (where.startsWith('/')) {
      const r = await call('create_task', { title: 'smoke folder', repos: [], folder: where });
      await refresh(); S.sel = r.task.id; window.TS.render();
      const done4 = await finish(r.task, null);
      if (!done4.includes('your folder stays')) throw new Error(`unexpected: ${done4}`);
      ok('a folder task finishes and leaves the folder');
    }
    // Task order: dragging a card above another moves it, and the order is what Rust keeps.
    {
      const a = (await call('create_task', { title: 'smoke first', repos: [] })).task.id;
      const b = (await call('create_task', { title: 'smoke second', repos: [] })).task.id;
      await refresh();
      const card = (id) => q(`#list .card[data-id="${id}"]`);
      const from = card(b).getBoundingClientRect(), to = card(a).getBoundingClientRect();
      const at = (el, type, x, y) => el.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, button: 0, bubbles: true }));
      at(card(b), 'pointerdown', from.left + 10, from.top + 10);
      at(document, 'pointermove', to.left + 10, to.top + 4);
      if (!card(a).classList.contains('drop-before')) throw new Error('no drop line while dragging a task');
      at(document, 'pointerup', to.left + 10, to.top + 4);
      await until('order saved', async () => {
        const ids = (await call('state')).tasks.map((t) => t.id);
        return ids.indexOf(b) === ids.indexOf(a) - 1;
      });
      await call('cancel', { taskId: a }); await call('cancel', { taskId: b });
      await refresh();
      ok('task order: dragging a card above another is saved');
    }
    // 5. History: the finished tasks above are listed, newest first, with their outcome.
    click('#histBtn');
    await until('history', () => dlgText().includes('finished task'));
    if (!/done|cancelled/.test(dlgText())) throw new Error(`history lacks outcomes: ${dlgText()}`);
    click('#dlg [data-a="ok"]');
    await until('history closed', () => !q('#dlg').open);
    ok('history lists the finished tasks');
    log(`PASS (${step} steps)`);
  } catch (e) {
    log(`FAIL after step ${step}: ${e.message}`);
  }
})();
