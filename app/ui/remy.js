// Floating Remy: the small draggable Remy, his opened card, and the command bar (Ctrl+Alt+Space).
(function () {
  'use strict';
  const { call, on, face, ICON, WAVE, esc, left, planName, ago } = window.TDM;
  const $ = (id) => document.getElementById(id);
  const body = document.body;

  const S = { view: 'mini', act: 'idle', goal: '', step: '', steps: 0, voice: true, account: {}, prefs: {}, recent: [], hintTimer: 0, doneTimer: 0 };

  const buddyFace = face($('buddyFace'), { width: 84 });
  const medFace = face($('medFace'), { width: 42, shadow: false, still: true });
  const cmdFace = face($('cmdFace'), { width: 42, shadow: false, still: true });
  $('nowWave').innerHTML = WAVE;

  const MOOD = { idle: 'look', listening: 'surprised', working: 'look', done: 'happy', ask: 'surprised' };

  // ---- views ----
  function setView(v, tell) {
    if (S.view === v && !tell) return;
    S.view = v;
    body.dataset.view = v;
    $('med').hidden = v !== 'med';
    $('cmd').hidden = v !== 'cmd';
    $('hint').hidden = v !== 'hint';
    $('buddy').setAttribute('aria-label', v === 'med' ? 'Make Remy small' : 'Open Remy');
    if (tell !== false) call('remy_view', { view: v }).catch(() => {});
    if (v === 'cmd') { fillSuggestions(); setTimeout(() => $('cmdIn').focus(), 30); }
    if (v === 'med') { loadRecent(); setTimeout(() => $('ask').focus({ preventScroll: true }), 60); }
  }

  function hint(text, isErr, ms) {
    if (!text || S.view === 'med' || S.view === 'cmd') return;
    $('hint').textContent = text;
    $('hint').classList.toggle('err', !!isErr);
    setView('hint');
    clearTimeout(S.hintTimer);
    S.hintTimer = setTimeout(() => { if (S.view === 'hint') setView('mini'); }, ms || 4500);
  }

  // ---- what Remy is doing ----
  function setAct(a) {
    S.act = a;
    body.dataset.act = a;
    const mood = MOOD[a] || 'look';
    buddyFace.set(mood); medFace.set(mood === 'surprised' ? 'look' : mood);
    // Top corner: a "…" while he works on a job, a ✓ when it's done.
    $('badge').hidden = a !== 'done' && a !== 'working';
    $('badge').classList.toggle('busy', a === 'working');
    $('badge').innerHTML = a === 'working' ? '<i></i><i></i><i></i>' : '\u2713';
    paint();
  }

  function paint() {
    const acc = S.account || {};
    const name = (S.prefs.display_name || acc.name || '').trim();
    const titles = { idle: name ? 'Hi, ' + name + '.' : 'Hi.', listening: 'Listening…', working: 'On it.', done: 'Done.', ask: 'Needs your ok.' };
    $('medTitle').textContent = titles[S.act] || 'Hi.';
    const l = left(acc);
    $('medPlan').textContent = acc.signed_in ? planName(acc) + (l && acc.plan !== 'god' ? ' · ' + l : '') : 'Not signed in';
    const T = {
      idle: ['Nothing running', S.voice ? 'Say "Remy" or tap Type.' : 'Listening is off. Tap Talk to turn it on.'],
      listening: ['Listening…', S.step || 'hearing you'],
      working: [S.goal || 'Working', S.step || 'starting'],
      done: ['Done.', S.step || S.goal || ''],
      ask: ['Waiting for your yes', S.step || 'Check the card on screen.'],
    }[S.act];
    $('nowT').textContent = T[0];
    $('nowS').textContent = T[1];
    $('nowWave').className = S.act === 'listening' ? 'live' : '';
    $('working').hidden = S.act !== 'working';
    $('progBar').style.width = Math.min(90, 15 + S.steps * 12) + '%';
    $('workChip').textContent = 'step ' + Math.max(1, S.steps);
    $('qTalk').innerHTML = ICON.mic + (S.voice ? 'Talk' : 'Talk · off');
    $('qTalk').classList.toggle('on', S.voice);
    $('qTalk').setAttribute('aria-pressed', S.voice ? 'true' : 'false');
    $('qType').innerHTML = ICON.keys + 'Type';
    $('qAgents').innerHTML = ICON.agents + 'Agents';
    $('qSaved').innerHTML = ICON.saved + 'Saved';
  }

  async function loadRecent() {
    try {
      const turns = await call('conversation');
      S.recent = (Array.isArray(turns) ? turns : []).slice(-2).reverse();
    } catch (e) { S.recent = []; }
    $('recent').innerHTML = S.recent.length ? S.recent.map((t) =>
      '<div><b class="' + (t.error ? 'x' : '') + '">' + (t.error ? '×' : '✓') + '</b><span class="txt">' + esc(t.goal || t.text) + '</span><span class="ago">' + esc(ago(t.at)) + '</span></div>').join('')
      : '<div class="mut">Things Remy finishes show here.</div>';
  }

  const DEFAULTS = ['Open my downloads and sort by date', 'Find 3 cheap flights to Abuja and put them in a table', 'Reply to my last email', 'Make a folder called Bench Two'];
  async function fillSuggestions() {
    let goals = [];
    try {
      const turns = await call('conversation');
      (Array.isArray(turns) ? turns : []).slice().reverse().forEach((t) => { const g = (t.goal || '').trim(); if (g && !goals.includes(g)) goals.push(g); });
    } catch (e) {}
    goals = goals.slice(0, 4);
    DEFAULTS.forEach((d) => { if (goals.length < 4 && !goals.includes(d)) goals.push(d); });
    $('sugg').innerHTML = goals.map((g, i) => '<button type="button" data-goal="' + esc(g) + '">' + esc(g) + (i === 0 ? '<span class="kbd k">↵</span>' : '') + '</button>').join('');
  }

  // ---- doing things ----
  let reqN = 0;
  async function run(goal, from) {
    goal = (goal || '').trim();
    if (!goal) return;
    S.goal = goal; S.step = ''; S.steps = 0;
    setAct('working');
    if (from === 'cmd') setView('mini');
    try {
      const r = await call('run', { id: 'remy-' + Date.now() + '-' + (++reqN), goal });
      finished(r && r.answer, false);
    } catch (e) {
      finished(String(e && e.message || e), true);
    }
  }

  function finished(text, isErr) {
    S.step = text || '';
    if (isErr) { setAct('idle'); hint(text, true, 7000); }
    else { setAct('done'); hint(text ? (text.length > 120 ? text.slice(0, 117) + '…' : text) : 'Done ✓', false, 6000); }
    clearTimeout(S.doneTimer);
    S.doneTimer = setTimeout(() => { if (S.act === 'done') setAct('idle'); }, 20000);
    if (S.view === 'med') loadRecent();
  }

  // ---- events from Tandem ----
  on('view', (p) => { if (p.view && p.view !== S.view) setView(p.view, false); });
  on('focus', (p) => {
    const v = p.view;
    if (v === 'compose' || v === 'welcome') setView('cmd', false);
    else if (v === 'compact' || v === 'rest' || v === 'pebble') setView('mini', false);
  });
  on('widget_blur', () => { if (S.view === 'cmd') setView('mini'); });
  on('request', (p) => { S.goal = p.goal || ''; S.step = ''; S.steps = 0; setAct('working'); hint('On it: ' + (p.goal || ''), false, 3500); });
  on('step', (p) => {
    if (p.phase === 'dispatched' && p.message) { S.step = p.message; S.steps++; if (S.act !== 'working') setAct('working'); else paint(); }
  });
  on('result', (p) => { if (S.act === 'working') finished(p.answer, false); });
  on('run_error', (p) => { if (S.act === 'working') finished(p.message, true); });
  on('state', (p) => {
    if (p.state === 'review') { setAct('ask'); }
    else if (p.state === 'running' && S.act !== 'working') setAct('working');
    else if (p.state === 'idle' && (S.act === 'working' || S.act === 'ask')) setAct('idle');
  });
  on('hearing', (p) => {
    if (p.on) { S.step = p.text && p.text !== 'Listening…' ? '"' + p.text + '"' : ''; if (S.act !== 'working') setAct('listening'); if (S.view === 'mini') hint('Listening…', false, 3000); }
    else if (S.act === 'listening') setAct('idle');
  });
  // Learn mode: a red dot on Remy while your clicks are being noted.
  on('teach', (p) => { $('buddy').classList.toggle('teaching', !!(p && p.on)); });
  on('halt', () => { if (S.act !== 'idle') { S.step = 'Stopped.'; setAct('idle'); hint('Stopped.', false, 2500); } });
  on('notice', (p) => hint(p.message, p.error, 6000));
  on('account', (a) => { S.account = a || {}; paint(); });
  on('settings', (snap) => apply(snap));

  function apply(snap) {
    if (!snap) return;
    S.prefs = snap.prefs || {};
    S.account = snap.account || S.account;
    S.voice = snap.voice_active !== false;
    paint();
  }

  // ---- dragging and clicking Remy ----
  let drag = null;
  $('buddy').addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    drag = { sx: e.screenX, sy: e.screenY, ox: e.clientX, oy: e.clientY, moved: false, raf: 0 };
    $('buddy').setPointerCapture(e.pointerId);
  });
  $('buddy').addEventListener('pointermove', (e) => {
    if (!drag) return;
    if (!drag.moved && Math.abs(e.screenX - drag.sx) + Math.abs(e.screenY - drag.sy) > 4) {
      drag.moved = true;
      // Dragging the opened card moves the small Remy: fold first, then drag from his middle.
      if (S.view !== 'mini') { setView('mini'); drag.ox = 66; drag.oy = 52; }
    }
    if (drag.moved && !drag.raf) {
      drag.raf = requestAnimationFrame(() => { if (drag) { drag.raf = 0; call('move_widget', { x: drag.ox, y: drag.oy }).catch(() => {}); } });
    }
  });
  $('buddy').addEventListener('pointerup', () => {
    const d = drag; drag = null;
    if (d && !d.moved) setView(S.view === 'med' ? 'mini' : 'med');
  });
  $('buddy').addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); setView(S.view === 'med' ? 'mini' : 'med'); } });
  $('hint').addEventListener('click', () => setView('med'));
  $('shrink').addEventListener('click', () => setView('mini'));
  $('full').addEventListener('click', (e) => { e.preventDefault(); call('show', { surface: 'console' }); setView('mini'); });
  $('stop').addEventListener('click', () => call('stop').catch(() => {}));
  $('qTalk').addEventListener('click', async () => {
    try { const r = await call('ears_toggle'); S.voice = !!(r && r.listening); paint(); hint(S.voice ? 'Listening for "Remy" again.' : 'Listening is off.', false, 2500); } catch (e) {}
  });
  $('qType').addEventListener('click', () => setView('cmd'));
  $('qAgents').addEventListener('click', () => { call('show', { surface: 'console', tab: 'agents' }); setView('mini'); });
  $('qSaved').addEventListener('click', () => { call('show', { surface: 'console', tab: 'saved' }); setView('mini'); });
  $('askForm').addEventListener('submit', (e) => { e.preventDefault(); const v = $('ask').value; $('ask').value = ''; run(v, 'med'); });

  // ---- the command bar ----
  $('cmdForm').addEventListener('submit', (e) => {
    e.preventDefault();
    const v = $('cmdIn').value.trim() || (sel >= 0 ? sugg()[sel].dataset.goal : '');
    $('cmdIn').value = ''; sel = -1;
    run(v, 'cmd');
  });
  let sel = -1;
  const sugg = () => Array.from($('sugg').querySelectorAll('button'));
  $('sugg').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) run(b.dataset.goal, 'cmd'); });
  $('cmdIn').addEventListener('keydown', (e) => {
    const list = sugg();
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      sel = (sel + (e.key === 'ArrowDown' ? 1 : -1) + list.length + 1) % (list.length + 1) - 1;
      if (sel < -1) sel = list.length - 1;
      list.forEach((b, i) => b.classList.toggle('sel', i === sel));
      if (sel >= 0) $('cmdIn').value = list[sel].dataset.goal;
    }
  });
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') { if (S.view === 'cmd' || S.view === 'med') setView('mini'); }
  });

  // ---- start ----
  async function boot() {
    try { apply(await call('snapshot')); } catch (e) {}
    try { S.account = await call('account'); } catch (e) {}
    setAct('idle');
    paint();
  }
  boot();
})();
