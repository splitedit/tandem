// Remy's notch at the top of the screen: what he is doing, his question before a risky step, and the
// app itself (Chat, Agents, Remembered, Settings, and the talk section). Resting the mouse on it for a
// second fills the circle and opens the app. notch.rs puts the window there, tells this page when the
// mouse is over it (everything around it lets clicks through) and, on a Mac, how big its own notch is.
(function () {
  'use strict';
  const { call, invoke, on, face, ICON, esc, left, planName, ago, inApp } = window.TDM;
  const $ = (id) => document.getElementById(id);
  const qa = (sel, root) => Array.from((root || document).querySelectorAll(sel));
  const body = document.body;

  const S = { snap: null, prefs: {}, account: {}, tab: 'chat', live: null, book: null, voice: true, mode: 'drive',
    act: 'idle', line: '', steps: 0, goal: '', card: null, teach: false, over: false, hold: false,
    place: { w: window.innerWidth, max: window.innerHeight, hww: 0, hwh: 0 } };

  // =================== the notch ===================
  const HOLD_MS = 1000;          // how long the mouse rests on the notch before the app opens
  const AWAY_MS = 600;           // how long after the mouse leaves before the app closes
  const NAP_MS = 2 * 60 * 1000;  // nothing said, no job and no mouse for this long: Remy naps
  let view = 'shut', holdT = 0, awayT = 0, napT = 0, actT = 0, clockT = 0;
  const BUSY = ['warm', 'work', 'done', 'listen', 'error', 'teach'];

  // The size of the notch in each view, measured from the top centre of the screen.
  function size() {
    const p = S.place, hw = p.hww > 0;
    if (view === 'open') return [Math.min(820, p.w - 24), Math.min(692 + p.hwh, p.max - 16)];
    if (view === 'ask') return [380, $('ask').offsetHeight];
    if (view === 'load') return [Math.max(148, hw ? p.hww + 68 : 0), 92 + p.hwh];
    if (BUSY.includes(S.act)) return [Math.max(158, hw ? p.hww + 68 : 0), 80 + p.hwh];
    return hw ? [p.hww + 68, p.hwh] : [128, 50];
  }
  function layout() {
    body.dataset.view = view;
    body.dataset.act = S.act;
    body.classList.toggle('busy', BUSY.includes(S.act));
    const open = Math.min(820, S.place.w - 24);
    document.documentElement.style.setProperty('--pw', open + 'px');
    document.documentElement.style.setProperty('--ph', Math.min(692 + S.place.hwh, S.place.max - 16) + 'px');
    const [w, h] = size();
    $('nt').style.width = w + 'px';
    $('nt').style.height = h + 'px';
    // Only this part of the window takes the mouse; clicks anywhere else reach the app behind it.
    const tucked = body.classList.contains('gone') || (body.classList.contains('tuck') && view === 'shut' && !BUSY.includes(S.act));
    const cx = window.innerWidth / 2;
    call('notch', { zone: tucked ? [0, 0, 0, 0] : [cx - w / 2, 0, w, h], open: view === 'open' }).catch(() => {});
  }
  function setView(v) {
    if (view === v) return;
    const was = view;
    view = v;
    clearTimeout(awayT);
    if (v === 'open') { S.hold = false; showTab(S.tab); }
    if (was === 'open') { suggest(false); quitAsk(false); if (document.activeElement) document.activeElement.blur(); }
    layout(); paintNow(); nap();
  }
  // What the closed notch goes back to: the question if Remy is waiting, else the small notch.
  const rest = () => (S.card ? 'ask' : 'shut');
  function close() { clearTimeout(holdT); setView(rest()); }

  // Typing in the app keeps it open while the mouse is elsewhere (it closes when you click away).
  function typing() { const a = document.activeElement; return document.hasFocus() && a && /^(INPUT|TEXTAREA|SELECT)$/.test(a.tagName); }
  function hover(over) {
    if (S.over === over) return;
    S.over = over;
    clearTimeout(holdT); clearTimeout(awayT);
    if (over) {
      S.hold = false;
      if (S.act === 'sleep') setAct('idle');
      if (view === 'shut') { setView('load'); holdT = setTimeout(() => setView('open'), HOLD_MS); }
    } else if (view === 'load') setView('shut');
    else if (view === 'open' && !S.hold) awayT = setTimeout(() => { if (!S.over && !typing()) close(); }, AWAY_MS);
    nap();
  }
  on('hover', (p) => hover(!!p.over));
  if (!inApp) { $('nt').addEventListener('mouseenter', () => hover(true)); $('nt').addEventListener('mouseleave', () => hover(false)); }
  // The window lost the keyboard: you clicked another app.
  on('widget_blur', () => { S.hold = false; if (view === 'open' && !S.over) close(); });
  $('hit').addEventListener('click', () => { clearTimeout(holdT); setView('open'); });
  $('hide').addEventListener('click', close);
  window.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    if (!$('sugg').hidden) { suggest(false); return; }
    if (view === 'open') close(); else if (view === 'ask') answer(false);
  });
  // Opened from the tray, a shortcut or by starting Tandem again: stays until you click elsewhere.
  on('open', (p) => {
    clearTimeout(holdT);
    const t = { agents: 'agents', saved: 'saved', memory: 'saved', settings: 'set', set: 'set', chat: 'chat' }[p.tab];
    if (t) S.tab = t;
    if (view === 'open') { if (t) showTab(t); } else setView('open');
    S.hold = !S.over;
    if (p.typing) { suggest(true); setTimeout(() => $('box').focus({ preventScroll: true }), 80); }
  });
  // An agent needs to click what is under the notch.
  on('make_way', () => { S.over = false; clearTimeout(holdT); if (view === 'open' || view === 'load') setView(rest()); });
  on('tuck', (p) => { body.classList.toggle('tuck', !!p.on); layout(); });
  on('place', place);
  function place(p) {
    if (!p || !p.w) return;
    S.place = p;
    const r = document.documentElement.style;
    r.setProperty('--hw', (p.hww || 0) + 'px'); r.setProperty('--hh', (p.hwh || 0) + 'px');
    body.classList.toggle('hw', p.hww > 0);
    layout();
  }

  // ---------- what Remy is doing ----------
  function setAct(a) {
    clearTimeout(actT);
    S.act = a;
    layout(); paintNow(); nap();
  }
  function settle() { setAct(S.teach ? 'teach' : 'idle'); }
  const working = () => S.act === 'warm' || S.act === 'work';
  function nap() {
    clearTimeout(napT);
    if (S.act !== 'idle' || view !== 'shut' || S.over) return;
    napT = setTimeout(() => { if (S.act === 'idle' && view === 'shut' && !S.over) setAct('sleep'); }, NAP_MS);
  }
  function finished(text, error) {
    if (/^stopped\.?$/i.test((text || '').trim())) { S.line = 'Stopped.'; settle(); return; }
    S.line = text || '';
    setAct(error ? 'error' : 'done');
    actT = setTimeout(settle, error ? 8000 : 6000);
  }
  function paintNow() {
    const card = S.card;
    const a = card ? 'ask' : working() ? 'work' : S.act;
    $('dock').className = 'tk act-' + a;
    const T = card ? ['Waiting for your yes', card.label || 'Remy wants to go ahead.']
      : working() ? [S.goal || 'On it', S.line || 'starting']
      : S.act === 'listen' ? ['Listening\u2026', S.line || 'hearing you']
      : S.act === 'done' ? ['Done.', S.line]
      : S.act === 'error' ? ['That didn\u2019t work.', S.line]
      : S.act === 'teach' ? ['Teach me is on', 'Click through an app and I note where its buttons are.']
      : ['Nothing running', S.line === 'Stopped.' ? S.line : S.voice ? 'Say "Remy" or tap Type.' : 'Listening is off. Tap Talk to turn it on.'];
    $('nowT').textContent = T[0]; $('nowS').textContent = T[1]; $('nowS').title = T[1];
    $('stepN').textContent = 'step ' + Math.max(1, S.steps);
    $('prog').style.transform = 'scaleX(' + Math.min(0.92, 0.15 + S.steps * 0.12) + ')';
  }

  on('request', (p) => {
    S.goal = p.goal || ''; S.line = ''; S.steps = 0;
    S.live = { goal: S.goal, steps: [] };
    setAct('warm'); paintLive(); paintRunning();
  });
  on('step', (p) => {
    if (p.phase !== 'dispatched' || !p.message) return;
    S.line = p.message; S.steps++;
    if (S.live) S.live.steps.push(p.message);
    if (S.act !== 'work') setAct(S.steps > 1 ? 'work' : 'warm'); else paintNow();
    paintLive(); paintRunning();
  });
  on('result', (p) => finished(p.answer, false));
  on('run_error', (p) => finished(p.message, true));
  on('settled', () => { S.live = null; paintRunning(); });
  on('turn_saved', () => { S.live = null; loadChat(); paintRunning(); });
  on('chat_changed', () => loadChat());
  on('halt', () => { S.live = null; S.line = 'Stopped.'; settle(); loadChat(); paintRunning(); });
  on('state', (p) => { if (p.state === 'idle' && working()) actT = setTimeout(() => { if (working()) settle(); }, 1500); });
  on('hearing', (p) => {
    if (p.on) {
      if (working()) return;
      S.line = p.text && p.text !== 'Listening\u2026' ? '"' + p.text + '"' : '';
      if (S.act === 'listen') paintNow(); else setAct('listen');
    } else if (S.act === 'listen') { S.line = ''; settle(); }
  });
  on('notice', (p) => { if (p.error && !working()) finished(p.message, true); });
  on('teach', (p) => { S.teach = !!(p && p.on); if (!working()) settle(); });
  $('stop').innerHTML = ICON.stop + 'Stop';
  $('stop').addEventListener('click', () => { if (S.act === 'listen') toggleEars(); else call('stop').catch(() => {}); });

  // ---------- "Remy needs your ok" ----------
  function review(c) {
    clearInterval(clockT);
    S.card = c && c.nonce ? c : null;
    if (S.card) {
      $('askQ').textContent = c.label || 'Remy wants to go ahead.';
      $('askW').textContent = c.reason || '';
      const tick = () => { const s = Math.max(0, Math.round(((c.expires || 0) - Date.now()) / 1000)); $('askC').textContent = c.expires ? s + ' s' : ''; };
      tick(); clockT = setInterval(tick, 500);
      clearTimeout(holdT);
      if (view !== 'open') setView('ask');
    } else if (view === 'ask') setView('shut');
    layout(); paintNow(); paintRunning();
  }
  async function answer(allow) {
    const c = S.card; if (!c) return;
    review(null);
    try { await call('review', { nonce: c.nonce, allow }); } catch (e) {}
  }
  on('review', review);
  on('review_done', () => review(null));
  $('askYes').addEventListener('click', () => answer(true));
  $('yes').addEventListener('click', () => answer(true));
  ['askNo', 'askX', 'no'].forEach((id) => $(id).addEventListener('click', () => answer(false)));

  // ---------- Type, and the Ask box ----------
  const IDEAS = ['Open my downloads and sort by date', 'Find 3 cheap flights to Abuja and put them in a table', 'Reply to my last email', 'Make a folder called Bench Two'];
  async function suggest(open) {
    $('sugg').hidden = !open;
    $('type').setAttribute('aria-expanded', open ? 'true' : 'false');
    if (!open) return;
    let goals = [];
    try { (await call('conversation') || []).slice().reverse().forEach((t) => { const g = (t.goal || '').trim(); if (g && !goals.includes(g)) goals.push(g); }); } catch (e) {}
    goals = goals.slice(0, 4);
    IDEAS.forEach((d) => { if (goals.length < 4 && !goals.includes(d)) goals.push(d); });
    $('sugg').innerHTML = goals.map((g) => '<button type="button">' + esc(g.length > 80 ? g.slice(0, 79) + '\u2026' : g) + '</button>').join('');
    qa('button', $('sugg')).forEach((b, i) => b.addEventListener('click', () => run(goals[i])));
  }
  $('type').innerHTML = ICON.keys + '<span>Type</span>';
  $('type').addEventListener('click', () => { const open = $('sugg').hidden; suggest(open); if (open) $('box').focus({ preventScroll: true }); });
  $('box').addEventListener('input', () => { if ($('box').value) suggest(false); });
  let n = 0;
  async function run(goal) {
    goal = (goal || '').trim();
    if (!goal) return;
    $('box').value = ''; $('box').blur(); suggest(false);
    showTab('chat');
    S.goal = goal; S.line = ''; S.steps = 0; S.live = { goal, steps: [] };
    setAct('warm'); paintLive();
    try { await call('run', { id: 'notch-' + Date.now() + '-' + (++n), goal }); if (working()) finished('', false); }
    catch (e) { if (working()) finished(String((e && e.message) || e), true); }
    S.live = null; loadChat(); paintRunning();
  }
  $('askForm').addEventListener('submit', (e) => { e.preventDefault(); run($('box').value); });

  // ---------- Quit ----------
  function quitAsk(on) {
    $('quitRow').classList.toggle('asking', on);
    $('quitT').textContent = on ? 'Quit Tandem?' : 'Quit Tandem';
    $('quitS').textContent = on ? 'Remy stops listening, and any running job stops.' : 'Closes Tandem fully. The \u00d7 only hides it.';
  }
  $('quitAsk').addEventListener('click', () => { quitAsk(true); $('quitNo').focus(); });
  $('quitNo').addEventListener('click', () => quitAsk(false));
  $('quitYes').addEventListener('click', () => {
    S.card = null; setView('shut'); setAct('idle');
    setTimeout(() => { body.classList.add('gone'); layout(); }, 450);
    setTimeout(() => { call('stop').catch(() => {}).then(() => call('quit')).catch(() => {}); }, 850);
  });

  // =================== the app ===================
  const LANGS = [['auto', 'Auto-detect', 'Any language you speak'], ['en', 'English'], ['es', 'Español'], ['fr', 'Français'], ['de', 'Deutsch'], ['pt', 'Português'], ['it', 'Italiano'], ['nl', 'Nederlands'], ['pl', 'Polski'], ['tr', 'Türkçe'], ['ru', 'Русский'], ['uk', 'Українська'], ['ar', 'العربية'], ['hi', 'हिन्दी'], ['bn', 'বাংলা'], ['zh', '中文'], ['ja', '日本語'], ['ko', '한국어'], ['id', 'Bahasa Indonesia'], ['vi', 'Tiếng Việt'], ['th', 'ไทย'], ['sw', 'Kiswahili']];
  function showTab(t) {
    if (!['chat', 'agents', 'saved', 'set'].includes(t)) t = 'chat';
    S.tab = t;
    qa('.tabs button').forEach((b) => { const on = b.dataset.tab === t; b.setAttribute('aria-selected', on); });
    ['chat', 'agents', 'saved', 'set'].forEach((k) => { $('t-' + k).hidden = k !== t; });
    if (t === 'chat') loadChat();
    if (t === 'agents') loadAgents();
    if (t === 'saved') loadSaved();
    if (t === 'set') paintSettings();
  }
  qa('.tabs button').forEach((b) => b.addEventListener('click', () => showTab(b.dataset.tab)));

  function paintHeader() {
    const a = S.account || {};
    const name = (S.prefs.display_name || a.name || '').trim();
    $('hello').textContent = name ? 'Hi, ' + name + '.' : 'Hi.';
    $('mPlan').textContent = planName(a);
    const l = left(a);
    const unlimited = a.plan === 'god' || a.plan === 'admin' || !a.limit;
    $('mLeft').textContent = unlimited ? (a.plan === 'admin' ? '' : 'unlimited') : l;
    // The bar starts full and empties as today's budget is used, like "19% left today" beside it.
    const pct = unlimited ? 100 : Math.max(0, Math.min(100, 100 * (1 - (a.used || 0) / a.limit)));
    $('mBar').style.width = pct + '%';
    $('pBar').style.width = pct + '%';
    $('pLeft').textContent = $('mLeft').textContent;
    $('pName').textContent = planName(a);
    $('pPrice').textContent = { god: '$16', mortal: '$0' }[a.plan || 'mortal'] || '';
    $('upgrade').hidden = a.plan === 'god' || a.plan === 'celestial' || a.plan === 'celestials' || a.plan === 'admin';
    $('aEmail').textContent = a.email || (a.signed_in ? 'Signed in' : 'Not signed in');
    $('aVer').textContent = 'Tandem ' + ((S.snap && S.snap.version) || '');
  }

  // ---------- chat ----------
  async function loadChat() {
    let turns = [], journal = [];
    try { turns = await call('conversation'); } catch (e) {}
    try { journal = await call('history'); } catch (e) {}
    const steps = {};
    (Array.isArray(journal) ? journal : []).forEach((r) => { if (r.phase === 'dispatched' && r.message) (steps[r.req_id] = steps[r.req_id] || []).push(r.message); });
    const box = $('chat');
    if (!turns.length && !S.live) {
      box.innerHTML = '<div class="empty"><span id="emptyFace"></span><b>Ready when you are.</b><span>Say "Remy" and what you want, or type it below.</span></div>';
      face($('emptyFace'), { width: 84, mood: 'happy' });
      return;
    }
    box.innerHTML = turns.map((t) => turnHtml(t.goal, t.text, steps[t.id], t.error)).join('') + (S.live ? liveHtml() : '');
    scrollDown();
  }
  function turnHtml(goal, text, steps, isErr) {
    // As in the design: what you asked, the steps Remy took, then his reply.
    return (goal ? '<div class="msg you">' + esc(goal) + '</div>' : '') +
      (steps && steps.length ? '<div class="steps">' + steps.slice(-8).map((s) => '<div><b>✓</b><span>' + esc(s) + '</span></div>').join('') + '</div>' : '') +
      '<div class="msg remy' + (isErr ? ' err' : '') + '">' + esc(text || 'Done.') + '</div>';
  }
  function liveHtml() {
    const L = S.live;
    return '<div id="liveTurn"><div class="msg you">' + esc(L.goal) + '</div>' +
      (L.steps.length ? '<div class="steps">' + L.steps.slice(-8).map((s, i, a) => '<div class="' + (i === a.length - 1 ? 'now' : '') + '"><b>' + (i === a.length - 1 ? '›' : '✓') + '</b><span>' + esc(s) + '</span></div>').join('') + '</div>' : '') +
      '<div class="msg remy wait">On it…</div></div>';
  }
  function paintLive() {
    const old = $('liveTurn');
    if (!S.live) { if (old) old.remove(); return; }
    if (old) old.outerHTML = liveHtml(); else { const e = $('chat').querySelector('.empty'); if (e) $('chat').innerHTML = ''; $('chat').insertAdjacentHTML('beforeend', liveHtml()); }
    scrollDown();
  }
  function scrollDown() { const p = $('t-chat'); p.scrollTop = p.scrollHeight; }

  // The switch for listening (Talk at the top, and Wake word in Settings).
  function paintMic() {
    $('talk').innerHTML = ICON.mic + '<span>' + (S.voice ? 'Talk' : 'Talk \u00b7 off') + '</span>';
    $('talk').setAttribute('aria-pressed', S.voice ? 'true' : 'false');
    $('talk').title = S.voice ? 'Listening for "Remy". Click to turn off.' : 'Listening is off. Click to turn on.';
    $('tgWake').classList.toggle('on', S.voice);
  }
  async function toggleEars() {
    try { const r = await call('ears_toggle'); S.voice = !!(r && r.listening); } catch (e) {}
    paintMic(); paintNow();
  }
  $('talk').addEventListener('click', toggleEars);

  // ---------- agents ----------
  function paintRunning() {
    const L = S.live;
    // The design's cards: a square for the state, the name, then one line in mono.
    $('running').innerHTML = S.card
      ? '<div class="acard"><span class="sq ask" aria-hidden="true"></span><div class="ac"><b>' + esc(S.goal || 'Remy') + '</b><span>Waiting for your yes</span></div></div>'
      : L
        ? '<div class="acard"><span class="sq" aria-hidden="true"></span><div class="ac"><b>' + esc(L.goal) + '</b><span>' + (L.steps.length ? 'Step ' + L.steps.length + ': ' + esc(L.steps[L.steps.length - 1]) : 'Getting started') + '</span></div><div class="acts"><button type="button" class="btn2" data-act="stop">Stop</button></div></div>'
        : '<div class="acard"><span class="sq off" aria-hidden="true"></span><div class="ac"><b>Nothing running</b><span>Jobs show here while they run</span></div></div>';
  }
  $('running').addEventListener('click', (e) => { if (e.target.closest('[data-act="stop"]')) call('stop').catch(() => {}); });

  const WHEN = { manual: 'Only when you say', 'every 30 minutes': 'Every 30 minutes', 'every 2 hours': 'Every 2 hours' };
  function whenText(s) {
    s = (s || 'manual').toLowerCase();
    if (WHEN[s]) return WHEN[s];
    const m = s.match(/^(daily|weekdays|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\s+(\d{1,2}:\d{2})$/);
    if (m) return (m[1] === 'daily' ? 'Every day' : m[1] === 'weekdays' ? 'Weekdays' : m[1].charAt(0).toUpperCase() + m[1].slice(1) + 's') + ' ' + m[2];
    return s;
  }
  async function loadAgents() {
    paintRunning();
    try { S.book = await invoke('agents_get'); } catch (e) { S.book = null; }
    const agents = (S.book && S.book.agents) || [];
    $('sched').innerHTML = agents.length ? agents.map((a) =>
      '<div class="acard"><span class="sq ' + (a.enabled ? 'on' : 'off') + '" aria-hidden="true"></span><div class="ac"><b>' + esc(a.name || 'Agent') + '</b><span title="' + esc(a.job) + '">' + esc(whenText(a.schedule)) + '</span></div>' +
      '<div class="acts"><button type="button" class="btn2" data-run="' + a.id + '">Run now</button>' +
      '<button type="button" class="tog' + (a.enabled ? ' on' : '') + '" data-flip="' + a.id + '" aria-label="' + esc(a.name) + (a.enabled ? ' on' : ' off') + '"></button></div></div>').join('')
      : '<p class="note-s" style="margin:0">No scheduled agents yet. Make one, or say "Remy, every weekday at 8:30 check my email".</p>';
  }
  $('sched').addEventListener('click', async (e) => {
    const run = e.target.closest('[data-run]'), flip = e.target.closest('[data-flip]');
    if (run) { try { await invoke('agent_run_now', { id: Number(run.dataset.run) }); } catch (err) { alertIn($('agErr'), err); } }
    if (flip && S.book) {
      const a = S.book.agents.find((x) => String(x.id) === flip.dataset.flip);
      if (a) { a.enabled = !a.enabled; try { S.book = await invoke('agents_save', { data: S.book }); } catch (err) {} loadAgents(); }
    }
  });
  $('newAgent').addEventListener('click', () => { $('agentForm').hidden = false; $('agName').focus(); });
  $('agCancel').addEventListener('click', () => { $('agentForm').hidden = true; });
  $('agentForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const book = S.book || { agents: [], facts: [], daily_limit: 40 };
    book.agents = (book.agents || []).concat([{ id: 0, name: $('agName').value.trim(), job: $('agJob').value.trim(), schedule: $('agWhen').value, enabled: true }]);
    try { S.book = await invoke('agents_save', { data: book }); $('agentForm').reset(); $('agentForm').hidden = true; $('agErr').textContent = ''; loadAgents(); }
    catch (err) { alertIn($('agErr'), err); }
  });
  function alertIn(el, err) { el.textContent = String((err && err.message) || err || 'That didn\u2019t work.'); }

  // ---------- remembered ----------
  async function loadSaved() {
    let notes = [], facts = [], flows = [];
    try { notes = ((await call('memory', { query: '' })) || {}).matches || []; } catch (e) {}
    try { const b = await invoke('agents_get'); S.book = b; facts = (b && b.facts) || []; } catch (e) {}
    const name = (S.prefs.display_name || '').trim();
    const items = []
      .concat(name ? [{ body: 'Call me ' + name, meta: 'about you', kind: 'name' }] : [])
      .concat(facts.map((f) => ({ body: f.text, meta: 'about you', kind: 'fact', id: f.id })))
      .concat(notes.map((x) => ({ body: x.body, meta: 'note · ' + ago(x.at), kind: 'note', id: x.id })));
    $('notes').innerHTML = items.length ? items.map((it) => '<div class="note"><div><b>' + esc(it.body) + '</b><span>' + esc(it.meta) + '</span></div>' +
      (it.kind === 'name' ? '' : '<button type="button" class="x" data-kind="' + it.kind + '" data-id="' + it.id + '" aria-label="Forget this" title="Forget this">×</button>') + '</div>').join('')
      : '<p class="note-s" style="margin:0">Nothing yet. Tell Remy something to remember below, or say "Remy, remember that…".</p>';
    try { flows = await call('workflows'); } catch (e) {}
    flows = Array.isArray(flows) ? flows : [];
    $('flows').innerHTML = flows.length ? flows.slice(0, 30).map((w) => '<div class="note"><div><b>' + esc(w.name || w.request) + '</b><span>' + (w.steps ? w.steps.length + ' steps' : '') + (w.request && w.name ? ' · "' + esc(w.request) + '"' : '') + '</span></div></div>').join('')
      : '<p class="note-s" style="margin:0">When you do the same job a few times, Remy offers to save it here.</p>';
  }
  $('notes').addEventListener('click', async (e) => {
    const b = e.target.closest('.x'); if (!b) return;
    if (b.dataset.kind === 'note') { try { await call('forget', { id: Number(b.dataset.id) }); } catch (err) {} }
    if (b.dataset.kind === 'fact' && S.book) { S.book.facts = S.book.facts.filter((f) => String(f.id) !== b.dataset.id); try { await invoke('agents_save', { data: S.book }); } catch (err) {} }
    loadSaved();
  });
  $('remForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const v = $('rem').value.trim(); if (!v) return;
    try { await call('memory', { query: v, save: true }); $('rem').value = ''; } catch (err) {}
    loadSaved();
  });

  // ---------- settings ----------
  function paintSettings() {
    const p = S.prefs;
    paintMic();
    $('tgHold').classList.toggle('on', p.hold_to_talk !== false);
    $('tgTalk').classList.toggle('on', p.talk_back !== false);
    $('tgPics').classList.toggle('on', p.pixels !== false);
    $('tgFast').classList.toggle('on', !!p.fast_mouse);
    const teaching = !!(S.snap && S.snap.teaching);
    $('teachBtn').textContent = teaching ? 'Stop' : 'Start';
    $('teachBtn').classList.toggle('on', teaching);
    $('tgShield').classList.toggle('on', p.incognito_shield !== false);
    $('tgLog').classList.toggle('on', !!p.thumbnails);
    $('safeAsk').classList.toggle('on', S.mode !== 'yolo');
    $('safeGo').classList.toggle('on', S.mode === 'yolo');
    $('safeNote').textContent = S.mode === 'yolo' ? 'Remy runs straight through. It still never types passwords or card numbers.' : 'Remy stops and asks before deleting, installing, paying or sending.';
    const tg = S.snap && S.snap.telegram;
    $('tgState').textContent = tg ? 'Linked. Message your bot to give Remy a job.' : 'Message Remy from your phone and it does the job on this computer.';
    $('tgOpen').textContent = tg ? 'Linked' : ($('tgGuide').hidden ? 'Connect' : 'Hide guide');
    $('tgOpen').disabled = !!tg;
    const fast = S.snap && S.snap.chrome_fast;
    $('chromeState').textContent = fast ? 'On \u00b7 ' + ((S.snap && S.snap.chrome_dir) || '') : 'Off \u00b7 Chrome is driven by looking at it (slower)';
    $('setVoice').value = p.remy_voice || 'bright';
    if (!$('setLang').options.length) $('setLang').innerHTML = LANGS.map(([k, l]) => '<option value="' + k + '">' + l + '</option>').join('');
    $('setLang').value = p.language || 'auto';
    settingsMics();
    $('chromeBtn').textContent = fast ? 'Redo setup' : 'Set it up';
    paintHeader();
  }
  async function setPref(k, v) {
    S.prefs[k] = v; paintSettings();
    try { await call('prefs', { draft: { [k]: v } }); } catch (e) {}
  }
  $('tgWake').addEventListener('click', toggleEars);
  $('tgHold').addEventListener('click', () => setPref('hold_to_talk', S.prefs.hold_to_talk === false));
  $('tgTalk').addEventListener('click', () => setPref('talk_back', S.prefs.talk_back === false));
  $('tgPics').addEventListener('click', () => setPref('pixels', S.prefs.pixels === false));
  $('tgFast').addEventListener('click', () => setPref('fast_mouse', !S.prefs.fast_mouse));
  $('teachBtn').addEventListener('click', async () => {
    try {
      const r = await call('teach', { on: !(S.snap && S.snap.teaching) });
      if (S.snap) S.snap.teaching = !!(r && r.on);
      if (r && r.said) $('teachNote').textContent = r.said;
    } catch (e) {}
    paintSettings();
  });
  $('tgShield').addEventListener('click', () => setPref('incognito_shield', S.prefs.incognito_shield === false));
  $('tgLog').addEventListener('click', () => setPref('thumbnails', !S.prefs.thumbnails));
  async function setMode(m) { S.mode = m; paintSettings(); try { await call('mode', { mode: m }); } catch (e) {} }
  $('safeAsk').addEventListener('click', () => setMode('drive'));
  $('safeGo').addEventListener('click', () => setMode('yolo'));
  $('tgOpen').addEventListener('click', () => { $('tgGuide').hidden = !$('tgGuide').hidden; paintSettings(); if (!$('tgGuide').hidden) $('tgBot').focus(); });
  $('tgForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    $('tgErr').textContent = '';
    try { await call('telegram_link', { bot: $('tgBot').value }); $('tgBot').value = ''; $('tgErr').style.color = '#8FCB8F'; $('tgErr').textContent = 'Token accepted. Now open your bot on your phone and send /start.'; }
    catch (err) { $('tgErr').style.color = ''; alertIn($('tgErr'), err); }
  });
  // How linking ended: /start arrived (linked) or it didn't work.
  on('telegram', (p) => {
    if (p && p.linked) { $('tgErr').style.color = '#8FCB8F'; $('tgErr').textContent = 'Linked \u2713 Message your bot to give Remy a job.'; call('snapshot').then(apply).catch(() => {}); }
    else if (p && p.error) { $('tgErr').style.color = ''; $('tgErr').textContent = p.error; }
  });
  $('chromeBtn').addEventListener('click', () => { call('chrome_fast_setup').catch(() => {}); $('chromeState').textContent = 'Setting up: Chrome closes for a few seconds\u2026'; });
  $('setVoice').addEventListener('change', () => setPref('remy_voice', $('setVoice').value));
  $('setLang').addEventListener('change', () => setPref('language', $('setLang').value));
  $('setMic').addEventListener('change', () => setPref('mic', $('setMic').value ? $('setMic').selectedOptions[0].textContent : ''));
  async function settingsMics() {
    try {
      const all = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'audioinput' && d.label && d.deviceId !== 'default' && d.deviceId !== 'communications');
      const cur = S.prefs.mic || '';
      $('setMic').innerHTML = '<option value="">System default</option>' + all.map((d) => '<option value="' + esc(d.deviceId) + '"' + (d.label === cur ? ' selected' : '') + '>' + esc(d.label) + '</option>').join('');
    } catch (e) {}
  }
  $('upgrade').addEventListener('click', () => call('open_site', { page: 'plans' }).catch(() => {}));
  // Signing out hides the notch and opens the setup window on the sign-in screen (hover.rs).
  $('signOut').addEventListener('click', () => { call('sign_out').catch(() => {}); });
  qa('[data-site]').forEach((b) => b.addEventListener('click', () => call('open_site', { page: b.dataset.site }).catch(() => {})));

  // =================== Tandem's events ===================
  function apply(snap) {
    if (!snap) return;
    S.snap = snap;
    S.prefs = snap.prefs || {};
    S.mode = snap.mode || 'drive';
    S.voice = snap.voice_active !== false;
    if (snap.account) S.account = snap.account;
    const key = { macos: 'Command', linux: 'Super' }[snap.os] || 'Windows';
    qa('[data-key]').forEach((e) => { e.textContent = key; });
    if (S.teach !== !!snap.teaching) { S.teach = !!snap.teaching; if (!working()) settle(); }
    paintHeader(); paintMic(); paintNow();
    if (S.tab === 'set') paintSettings();
  }
  on('settings', apply);
  on('account', (a) => { S.account = a || {}; paintHeader(); });
  on('chrome_step', (p) => {
    const step = (p && p.step) || 0;
    if (step === 0) $('chromeState').textContent = 'That didn\u2019t finish: ' + ((p && p.error) || 'unknown problem');
    else if (step >= 4) call('snapshot').then(apply).catch(() => {});
  });

  async function boot() {
    layout();
    try { place(await call('notch', { ready: true })); } catch (e) {}
    try { apply(await call('snapshot')); } catch (e) {}
    try { S.account = await call('account'); } catch (e) {}
    paintHeader(); paintMic(); paintNow(); paintRunning(); loadChat();
    try { review(await call('card')); } catch (e) {}
    nap();
  }
  boot();
})();
