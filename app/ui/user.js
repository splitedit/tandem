// Tandem's window in the user app: Remy's panel (Chat, Agents, Remembered, Settings) and the setup screens
// (signing in comes first). Talks to Tandem through `control` (hover.rs) and the agent commands (main.rs).
(function () {
  'use strict';
  const { call, invoke, on, face, ICON, WAVE, esc, left, planName, ago } = window.TDM;
  const $ = (id) => document.getElementById(id);
  const qa = (sel, root) => Array.from((root || document).querySelectorAll(sel));

  const S = { snap: null, prefs: {}, account: {}, tab: 'chat', busy: false, live: null, book: null, voice: true, mode: 'drive' };

  const panFace = face($('panFace'), { width: 56, shadow: false });

  // =================== panel ===================
  function showTab(t) {
    if (!['chat', 'agents', 'saved', 'set'].includes(t)) t = 'chat';
    S.tab = t;
    qa('.tabs button').forEach((b) => { const on = b.dataset.tab === t; b.classList.toggle('on', on); b.setAttribute('aria-selected', on); });
    ['chat', 'agents', 'saved', 'set'].forEach((k) => { $('t-' + k).hidden = k !== t; });
    $('msgForm').hidden = t !== 'chat';
    if (t === 'chat') loadChat();
    if (t === 'agents') loadAgents();
    if (t === 'saved') loadSaved();
    if (t === 'set') paintSettings();
  }
  qa('.tabs button').forEach((b) => b.addEventListener('click', () => showTab(b.dataset.tab)));
  $('minimize').addEventListener('click', () => call('hide').catch(() => {}));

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
    return (goal ? '<div class="msg you">' + esc(goal) + '</div>' : '') +
      '<div class="msg remy' + (isErr ? ' err' : '') + '">' + esc(text || 'Done.') + '</div>' +
      (steps && steps.length ? '<div class="steps">' + steps.slice(-8).map((s) => '<div><b>✓</b><span>' + esc(s) + '</span></div>').join('') + '</div>' : '');
  }
  function liveHtml() {
    const L = S.live;
    return '<div id="liveTurn"><div class="msg you">' + esc(L.goal) + '</div><div class="msg remy wait">On it…</div>' +
      (L.steps.length ? '<div class="steps">' + L.steps.slice(-8).map((s, i, a) => '<div class="' + (i === a.length - 1 ? 'now' : '') + '"><b>' + (i === a.length - 1 ? '›' : '✓') + '</b><span>' + esc(s) + '</span></div>').join('') + '</div>' : '') + '</div>';
  }
  function paintLive() {
    const old = $('liveTurn');
    if (!S.live) { if (old) old.remove(); return; }
    if (old) old.outerHTML = liveHtml(); else { const e = $('chat').querySelector('.empty'); if (e) $('chat').innerHTML = ''; $('chat').insertAdjacentHTML('beforeend', liveHtml()); }
    scrollDown();
  }
  function scrollDown() { const p = $('t-chat'); p.scrollTop = p.scrollHeight; }

  let n = 0;
  $('msgForm').addEventListener('submit', async (e) => {
    e.preventDefault();
    const goal = $('msg').value.trim();
    if (!goal) return;
    $('msg').value = '';
    S.live = { id: '', goal, steps: [] };
    paintLive();
    try { await call('run', { id: 'console-' + Date.now() + '-' + (++n), goal }); } catch (err) { /* the error turn is saved and shown below */ }
    S.live = null;
    loadChat();
  });
  $('micBtn').addEventListener('click', async () => {
    try { const r = await call('ears_toggle'); S.voice = !!(r && r.listening); paintMic(); } catch (e) {}
  });
  function paintMic() {
    $('micBtn').innerHTML = ICON.mic;
    $('micBtn').classList.toggle('on', S.voice);
    $('micBtn').setAttribute('aria-label', S.voice ? 'Listening for "Remy": on. Click to turn off.' : 'Listening for "Remy": off. Click to turn on.');
    $('micBtn').title = S.voice ? 'Listening for "Remy"' : 'Listening is off';
    $('tgWake').classList.toggle('on', S.voice);
  }

  on('request', (p) => { if (!S.live || S.live.goal !== p.goal) S.live = { id: p.req_id, goal: p.goal || '', steps: [] }; else S.live.id = p.req_id; if (S.tab === 'chat') paintLive(); paintRunning(); });
  on('step', (p) => { if (S.live && p.phase === 'dispatched' && p.message) { S.live.steps.push(p.message); if (S.tab === 'chat') paintLive(); paintRunning(); } });
  on('turn_saved', () => { S.live = null; if (S.tab === 'chat') loadChat(); paintRunning(); });
  on('settled', () => { setTimeout(() => { S.live = null; paintRunning(); }, 200); });
  on('halt', () => { S.live = null; if (S.tab === 'chat') loadChat(); paintRunning(); });
  on('chat_changed', () => { if (S.tab === 'chat') loadChat(); });

  // ---------- agents ----------
  function paintRunning() {
    const L = S.live;
    $('running').innerHTML = L
      ? '<div class="acard"><div class="t"><span class="chip">remy</span><span>' + esc(L.goal) + '</span></div><div class="s">' + (L.steps.length ? 'step ' + L.steps.length + ' · ' + esc(L.steps[L.steps.length - 1]) : 'starting') + '</div><div class="prog"><div style="width:' + Math.min(90, 15 + L.steps.length * 12) + '%"></div></div><div style="display:flex;gap:8px;margin-top:10px"><button type="button" class="btn2" data-act="stop">Stop</button></div></div>'
      : '<p class="note-s" style="margin:0">Nothing running. Say "Remy" and a job, or run a saved agent below.</p>';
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
      '<div class="row"><div><b>' + esc(a.name || 'Agent') + '</b><small>' + esc(whenText(a.schedule)) + ' · ' + esc(a.job) + '</small></div>' +
      '<div class="acts"><button type="button" class="btn2" data-run="' + a.id + '" style="min-height:32px;padding:4px 10px">Run now</button>' +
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
    $('tgState').textContent = tg ? 'Linked. Message your bot to give Remy a job.' : 'Message Remy from your phone and it does the job on this PC.';
    $('tgOpen').textContent = tg ? 'Linked' : ($('tgGuide').hidden ? 'Connect' : 'Hide guide');
    $('tgOpen').disabled = !!tg;
    const fast = S.snap && S.snap.chrome_fast;
    $('chromeState').textContent = fast ? 'On \u00b7 ' + ((S.snap && S.snap.chrome_dir) || 'C:\\ChromeDebug') : 'Off \u00b7 Chrome is driven by looking at it (slower)';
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
  $('tgWake').addEventListener('click', () => $('micBtn').click());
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
  $('signOut').addEventListener('click', async () => { try { await call('sign_out'); } catch (e) {} openSetup('signin'); });
  qa('[data-site]').forEach((b) => b.addEventListener('click', () => call('open_site', { page: b.dataset.site }).catch(() => {})));

  // =================== setup ===================
  const ORDER = ['hello', 'signin', 'code', 'volume', 'mic', 'talk', 'curious', 'source', 'lang', 'chrome', 'drive', 'charge', 'plans', 'done'];
  const EATS = [['mail', 'Emails'], ['res', 'Research'], ['sheet', 'Spreadsheets'], ['vid', 'Video editing'], ['des', 'Design'], ['code', 'Coding'], ['adm', 'Admin and forms'], ['soc', 'Social media']];
  const SRC = [['yt', 'YouTube'], ['tt', 'TikTok'], ['x', 'X'], ['ig', 'Instagram'], ['li', 'LinkedIn'], ['rd', 'Reddit'], ['gpt', 'ChatGPT'], ['cl', 'Claude'], ['gg', 'Google'], ['fr', 'A friend'], ['ot', 'Somewhere else']];
  const LANGS = [['auto', 'Auto-detect', 'Any language you speak'], ['en', 'English'], ['es', 'Español'], ['fr', 'Français'], ['de', 'Deutsch'], ['pt', 'Português'], ['it', 'Italiano'], ['nl', 'Nederlands'], ['pl', 'Polski'], ['tr', 'Türkçe'], ['ru', 'Русский'], ['uk', 'Українська'], ['ar', 'العربية'], ['hi', 'हिन्दी'], ['bn', 'বাংলা'], ['zh', '中文'], ['ja', '日本語'], ['ko', '한국어'], ['id', 'Bahasa Indonesia'], ['vi', 'Tiếng Việt'], ['th', 'ไทย'], ['sw', 'Kiswahili']];
  // Every setup screen needs its task done before Continue works (nothing is picked for you).
  const U = { i: 0, email: '', eats: [], src: '', lang: '', plan: '', chrome: '', micOk: false, micFail: false, faces: false, mic: null };

  $('dots').innerHTML = ORDER.map(() => '<span></span>').join('');
  $('google').innerHTML = ICON.google + 'Continue with Google';
  // Icons for the setup chips, as drawn in the design (pixel icons for work, brand marks for where you heard of us).
  const CHIP_ICONS = {"eats_mail": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#E8574A\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"3\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"9\" width=\"1\" height=\"1\"/></g></svg>", "eats_res": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#3E9BF5\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"10\" width=\"1\" height=\"1\"/></g></svg>", "eats_sheet": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#2FBF62\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"3\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"9\" width=\"1\" height=\"1\"/></g></svg>", "eats_vid": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#A35CF0\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"3\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"10\" width=\"1\" height=\"1\"/></g></svg>", "eats_des": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#F2549C\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"10\" width=\"1\" height=\"1\"/></g></svg>", "eats_code": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#F0B92B\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"10\" width=\"1\" height=\"1\"/></g></svg>", "eats_adm": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#F2802E\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"10\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"10\" width=\"1\" height=\"1\"/></g></svg>", "eats_soc": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 14 14\" shape-rendering=\"crispEdges\"><rect width=\"14\" height=\"14\" fill=\"#1FC3C9\"/><rect x=\"0\" y=\"12\" width=\"14\" height=\"2\" fill=\"#000\" opacity=\".25\"/><g fill=\"#FFFFFF\"><rect x=\"3\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"3\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"4\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"5\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"6\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"7\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"8\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"9\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"10\" y=\"7\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"6\" y=\"8\" width=\"1\" height=\"1\"/><rect x=\"4\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"5\" y=\"9\" width=\"1\" height=\"1\"/><rect x=\"3\" y=\"10\" width=\"1\" height=\"1\"/></g></svg>", "src_yt": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#FF0000\"/><path d=\"M9.5 7.5L17 12l-7.5 4.5z\" fill=\"#FFFFFF\"/></svg>", "src_tt": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#000000\"/><g transform=\"translate(-.8 -.6)\" fill=\"#25F4EE\"><path d=\"M12.5 4.5h3c.3 2 1.6 3.3 3.5 3.5v3c-1.3 0-2.5-.4-3.5-1v5.5a5 5 0 1 1-5-5v3a2 2 0 1 0 2 2z\"/></g><g transform=\"translate(.8 .6)\" fill=\"#FE2C55\"><path d=\"M12.5 4.5h3c.3 2 1.6 3.3 3.5 3.5v3c-1.3 0-2.5-.4-3.5-1v5.5a5 5 0 1 1-5-5v3a2 2 0 1 0 2 2z\"/></g><path d=\"M12.5 4.5h3c.3 2 1.6 3.3 3.5 3.5v3c-1.3 0-2.5-.4-3.5-1v5.5a5 5 0 1 1-5-5v3a2 2 0 1 0 2 2z\" fill=\"#FFFFFF\"/></svg>", "src_x": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#000000\"/><path d=\"M5.5 5.5h4l3.2 4.4 3.8-4.4h1.8l-4.8 5.6 5.5 7.4h-4l-3.5-4.8-4.2 4.8H5.5l5.2-6z\" fill=\"#FFFFFF\"/></svg>", "src_ig": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><defs><linearGradient id=\"igG\" x1=\"0\" y1=\"1\" x2=\"1\" y2=\"0\"><stop offset=\"0\" stop-color=\"#FEDA75\"/><stop offset=\".35\" stop-color=\"#FA7E1E\"/><stop offset=\".6\" stop-color=\"#D62976\"/><stop offset=\"1\" stop-color=\"#4F5BD5\"/></linearGradient></defs><rect width=\"24\" height=\"24\" fill=\"url(#igG)\"/><rect x=\"5\" y=\"5\" width=\"14\" height=\"14\" rx=\"4\" fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"1.8\"/><circle cx=\"12\" cy=\"12\" r=\"3.3\" fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"1.8\"/><circle cx=\"16.2\" cy=\"7.8\" r=\"1\" fill=\"#FFFFFF\"/></svg>", "src_li": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#0A66C2\"/><g fill=\"#FFFFFF\"><rect x=\"5.5\" y=\"10\" width=\"3\" height=\"8.5\"/><circle cx=\"7\" cy=\"6.8\" r=\"1.8\"/><path d=\"M10.5 10h3v1.4c.5-.9 1.6-1.6 3-1.6 2.3 0 3 1.5 3 3.6v5.1h-3v-4.5c0-1-.3-1.7-1.3-1.7s-1.7.7-1.7 1.7v4.5h-3z\"/></g></svg>", "src_rd": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#FF4500\"/><path d=\"M12 10l1-4.2 3.5.8\" fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"1.2\"/><circle cx=\"17\" cy=\"6.6\" r=\"1.5\" fill=\"#FFFFFF\"/><circle cx=\"6.5\" cy=\"11.5\" r=\"1.7\" fill=\"#FFFFFF\"/><circle cx=\"17.5\" cy=\"11.5\" r=\"1.7\" fill=\"#FFFFFF\"/><ellipse cx=\"12\" cy=\"14.5\" rx=\"6.5\" ry=\"4.5\" fill=\"#FFFFFF\"/><circle cx=\"9.5\" cy=\"14\" r=\"1.1\" fill=\"#FF4500\"/><circle cx=\"14.5\" cy=\"14\" r=\"1.1\" fill=\"#FF4500\"/><path d=\"M9.8 16.6c1.3.8 3.1.8 4.4 0\" fill=\"none\" stroke=\"#FF4500\" stroke-width=\".9\"/></svg>", "src_gpt": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#10A37F\"/><g fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"1.5\"><ellipse cx=\"12\" cy=\"12\" rx=\"6.5\" ry=\"3.2\"/><ellipse cx=\"12\" cy=\"12\" rx=\"6.5\" ry=\"3.2\" transform=\"rotate(60 12 12)\"/><ellipse cx=\"12\" cy=\"12\" rx=\"6.5\" ry=\"3.2\" transform=\"rotate(120 12 12)\"/></g></svg>", "src_cl": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#D97757\"/><g stroke=\"#FFFFFF\" stroke-width=\"2\" stroke-linecap=\"round\"><path d=\"M12 4.5v15M4.5 12h15M6.7 6.7l10.6 10.6M17.3 6.7L6.7 17.3\"/><path d=\"M9.1 5.2l5.8 13.6M18.8 9.1L5.2 14.9\" stroke-width=\"1.4\"/></g></svg>", "src_gg": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 48 48\"><rect width=\"48\" height=\"48\" fill=\"#FFFFFF\"/><g transform=\"translate(9 9) scale(.625)\"><path fill=\"#EA4335\" d=\"M24 9.5c3.54 0 6.71 1.22 9.21 3.6l6.85-6.85C35.9 2.38 30.47 0 24 0 14.62 0 6.51 5.38 2.56 13.22l7.98 6.19C12.43 13.72 17.74 9.5 24 9.5z\"/><path fill=\"#4285F4\" d=\"M46.98 24.55c0-1.57-.15-3.09-.38-4.55H24v9.02h12.94c-.58 2.96-2.26 5.48-4.78 7.18l7.73 6c4.51-4.18 7.09-10.36 7.09-17.65z\"/><path fill=\"#FBBC05\" d=\"M10.53 28.59c-.48-1.45-.76-2.99-.76-4.59s.27-3.14.76-4.59l-7.98-6.19C.92 16.46 0 20.12 0 24c0 3.88.92 7.54 2.56 10.78l7.97-6.19z\"/><path fill=\"#34A853\" d=\"M24 48c6.48 0 11.93-2.13 15.89-5.81l-7.73-6c-2.15 1.45-4.92 2.3-8.16 2.3-6.26 0-11.57-4.22-13.47-9.91l-7.98 6.19C6.51 42.62 14.62 48 24 48z\"/></g></svg>", "src_fr": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#F0B92B\"/><g fill=\"#FFFFFF\"><circle cx=\"9\" cy=\"9\" r=\"2.6\"/><circle cx=\"15.8\" cy=\"9.6\" r=\"2.2\"/><path d=\"M4.5 18.5c0-3 2-5 4.5-5s4.5 2 4.5 5z\"/><path d=\"M13.5 18.5c.2-1.6-.2-3-1-4 .9-.7 2-1 3.3-1 2.2 0 3.7 1.9 3.7 5z\"/></g></svg>", "src_ot": "<svg aria-hidden=\"true\" class=\"ci\" width=\"22\" height=\"22\" viewBox=\"0 0 24 24\"><rect width=\"24\" height=\"24\" fill=\"#A35CF0\"/><g fill=\"none\" stroke=\"#FFFFFF\" stroke-width=\"1.5\"><circle cx=\"12\" cy=\"12\" r=\"6.5\"/><ellipse cx=\"12\" cy=\"12\" rx=\"2.8\" ry=\"6.5\"/><path d=\"M5.5 12h13\"/></g></svg>"};
  const chip = (g, k, l) => '<button type="button" data-k="' + k + '">' + (CHIP_ICONS[g + '_' + k] || '') + '<span>' + l + '</span></button>';
  $('eats').innerHTML = EATS.map(([k, l]) => chip('eats', k, l)).join('');
  $('src').innerHTML = SRC.map(([k, l]) => chip('src', k, l)).join('');
  function paintLangs() {
    const q = $('langQ').value.trim().toLowerCase();
    $('langs').innerHTML = LANGS.filter(([k, l, d]) => !q || (l + ' ' + (d || '') + ' ' + k).toLowerCase().includes(q))
      .map(([k, l, d]) => '<button type="button" class="lrow' + (U.lang === k ? ' on' : '') + '" data-k="' + k + '"><span>' + l + (d ? '<small>' + d + '</small>' : '') + '</span><span class="tick">✓</span></button>').join('');
  }
  $('langQ').addEventListener('input', paintLangs);
  $('langs').addEventListener('click', (e) => { const b = e.target.closest('.lrow'); if (b) { U.lang = b.dataset.k; paintLangs(); paintStep(); } });
  $('eats').addEventListener('click', (e) => { const b = e.target.closest('button'); if (!b) return; const k = b.dataset.k; U.eats = U.eats.includes(k) ? U.eats.filter((x) => x !== k) : U.eats.concat([k]); b.classList.toggle('on'); paintStep(); });
  $('src').addEventListener('click', (e) => { const b = e.target.closest('button'); if (!b) return; U.src = b.dataset.k; qa('#src button').forEach((x) => x.classList.toggle('on', x === b)); paintStep(); });
  qa('#setup .plan').forEach((b) => b.addEventListener('click', () => {
    qa('#setup .plan').forEach((x) => x.classList.toggle('on', x === b));
    U.plan = b.dataset.plan;
    if (b.dataset.plan !== 'mortal') call('open_site', { page: 'plans' }).catch(() => {});
    paintStep();
  }));

  function signedIn() { return !!(S.account && S.account.signed_in); }

  function openSetup(at) {
    $('setup').hidden = false; $('panel').hidden = true;
    if (!U.faces) {
      U.faces = true;
      face($('helloFace'), { width: 170, mood: 'happy' });
      U.signFace = face($('signFace'), { width: 150 });
      face($('doneFace'), { width: 170, mood: 'happy' });
      // Remy at the top of every setup screen (the design's mascot).
      qa('#setup [data-face]').forEach((el) => face(el, { width: 112, mood: el.closest('[data-s="charge"],[data-s="plans"]') ? 'happy' : 'look' }));
    }
    go(ORDER.indexOf(at) >= 0 ? at : (signedIn() ? 'volume' : 'hello'));
  }
  function closeSetup() {
    stopMic();
    $('setup').hidden = true; $('panel').hidden = false;
    showTab(S.tab || 'chat');
  }
  // Remy says one short line on each setup screen after signing in, once per screen.
  const SETUP_LINES = {
    volume: 'Hi, I\u2019m Remy. Turn your volume up so you can hear me.',
    mic: 'Pick the microphone I should listen to.',
    talk: 'What should I call you? Tap the button and say your name.',
    curious: 'I\u2019m curious about you. What do you want help with?',
    charge: 'You\u2019re always in charge. I ask before anything risky.',
    source: 'How did you find Tandem?',
    lang: 'Which language do you speak?',
    chrome: 'Let me set up Chrome so I can work in it faster.',
    drive: 'Watch how I drive your apps.',
    done: 'You\u2019re all set. Just say Remy when you need me.',
  };
  const saidOn = {};
  function sayFor(name) {
    const line = SETUP_LINES[name];
    if (!line || saidOn[name] || !signedIn() || S.prefs.talk_back === false) return;
    saidOn[name] = true;
    call('say', { text: line }).catch(() => {});
  }
  function go(name) {
    if (name !== 'mic') stopMic();
    if (name !== 'volume') clearInterval(U.volT);
    U.i = Math.max(0, ORDER.indexOf(name));
    qa('.scr').forEach((s) => s.classList.toggle('on', s.dataset.s === name));
    if (name === 'mic') startMic();
    if (name === 'volume') startVolume();
    if (name === 'drive') resetDrive();
    if (name === 'signin') { $('signErr').textContent = ''; setTimeout(() => $('email').focus(), 60); }
    if (name === 'code') { $('emailShown').textContent = U.email; $('code').value = ''; $('codeErr').textContent = ''; setTimeout(() => $('code').focus(), 60); }
    if (name === 'talk') { if (!$('name').value) $('name').value = S.prefs.display_name || S.account.name || ''; nice(); }
    if (name === 'curious') $('dealName').textContent = 'So, ' + (myName() || 'friend') + '. Here\u2019s my deal.';
    if (name === 'lang') paintLangs();
    if (name === 'chrome') {
      const f = S.snap && S.snap.chrome_fast;
      if (S.snap && S.snap.chrome_dir) $('chDir').textContent = S.snap.chrome_dir;
      if (f) U.chrome = 'fast';
      chromeSteps(f ? 4 : (U.chrome === 'busy' ? U.chStep : 0));
      $('chromeAsk').hidden = !!f || U.chrome === 'busy';
      $('chromeStat').textContent = f ? 'fast chrome is on \u2713' : 'Chrome will close for a few seconds.';
    }
    sayFor(name);
    if (name === 'done') $('doneH').innerHTML = 'You\u2019re set, <span class="o">' + esc(myName() || 'friend') + '</span><span class="o">.</span>';
    paintStep();
  }
  // The account decides once it has been read; until then, what this PC remembered.
  function setupFinished() { return S.account && typeof S.account.setup_done === 'boolean' ? S.account.setup_done : !!S.prefs.setup_done; }
  function myName() { return ($('name').value || S.prefs.display_name || S.account.name || '').trim(); }
  function nice() { const v = $('name').value.trim(); $('nice').hidden = !v; $('nice').textContent = 'Nice to meet you, ' + v + '.'; $('sayName').textContent = '"my name is ' + (v || '\u2026') + '"'; }
  $('name').addEventListener('input', () => { nice(); paintStep(); });

  function paintStep() {
    const name = ORDER[U.i];
    qa('#dots span').forEach((d, i) => { d.className = i === U.i ? 'on' : i < U.i ? 'past' : ''; });
    $('dots').setAttribute('aria-label', 'Step ' + (U.i + 1) + ' of ' + ORDER.length);
    const back = U.i > 0 && name !== 'done' && !(signedIn() && ORDER[U.i - 1] === 'code') && !(signedIn() && name === 'volume');
    $('sBack').classList.toggle('hide', !back);
    $('sSkip').classList.add('hide');
    const labels = { hello: 'Let\u2019s set me up', signin: U.sending ? 'Sending your code\u2026' : 'Send me a code', code: 'Verify', plans: 'Start with Mortal', done: 'Start using Tandem' };
    $('sNext').textContent = labels[name] || 'Continue';
    let off = false;
    if (name === 'signin') off = !/^[^\s@]+@[^\s@]+\.[a-z]{2,}$/i.test($('email').value.trim()) || U.sending;
    if (name === 'code') off = $('code').value.replace(/\D/g, '').length < 6 || U.verifying;
    if (name === 'code' && U.verifying) $('sNext').textContent = 'Checking\u2026';
    if (name === 'talk') off = !$('name').value.trim();
    if (name === 'mic') off = !(U.micOk || U.micFail);
    if (name === 'curious') off = !U.eats.length && !$('eatsOther').value.trim();
    if (name === 'source') off = !U.src;
    if (name === 'lang') off = !U.lang;
    if (name === 'chrome') off = !(U.chrome === 'skip' || U.chrome === 'fast' || (S.snap && S.snap.chrome_fast));
    if (name === 'volume') off = !(U.vol > 0 || U.volFail);
    if (name === 'drive') off = U.drive !== 3;
    if (name === 'plans') off = !U.plan;
    if (name === 'plans' && U.plan === 'god') $('sNext').textContent = 'Unlock God mode';
    if (name === 'plans' && U.plan === 'cel') $('sNext').textContent = 'Talk to us, then start';
    $('sNext').classList.toggle('off', off);
    $('sNext').disabled = off;
    $('waitWeb').hidden = !(S.account && S.account.signing_in) || name !== 'signin';
  }
  $('email').addEventListener('input', paintStep);
  $('email').addEventListener('keydown', (e) => { if (e.key === 'Enter') $('sNext').click(); });
  // The accounts service sends 6 or 8 digits (its setting); a full 8 is checked straight away.
  $('code').addEventListener('input', () => { $('code').value = $('code').value.replace(/\D/g, '').slice(0, 10); paintStep(); if ($('code').value.length === 8) $('sNext').click(); });
  $('name').addEventListener('keydown', (e) => { if (e.key === 'Enter') $('sNext').click(); });

  async function sendCode() {
    U.sending = true; paintStep(); $('signErr').textContent = '';
    try { await call('email_code', { email: U.email }); U.sending = false; return true; }
    catch (err) { U.sending = false; alertIn($('signErr'), err); paintStep(); if (U.signFace) U.signFace.set('surprised'); return false; }
  }
  $('google').addEventListener('click', () => { $('signErr').textContent = ''; call('sign_in', { with: 'google' }).catch((e) => alertIn($('signErr'), e)); setTimeout(paintStep, 300); });
  $('reopen').addEventListener('click', () => call('sign_in', { with: 'google' }).catch(() => {}));
  $('resend').addEventListener('click', async () => { $('codeErr').textContent = ''; const ok = await sendCode(); $('codeErr').style.color = ok ? '#8FCB8F' : ''; $('codeErr').textContent = ok ? 'New code sent.' : $('signErr').textContent; });
  $('otherEmail').addEventListener('click', () => go('signin'));

  $('sNext').addEventListener('click', async () => {
    const name = ORDER[U.i];
    if (name === 'hello') return go(signedIn() ? 'volume' : 'signin');
    if (name === 'signin') {
      U.email = $('email').value.trim();
      if (await sendCode()) go('code');
      return;
    }
    if (name === 'code') {
      U.verifying = true; paintStep(); $('codeErr').textContent = ''; $('codeErr').style.color = '';
      try { S.account = await call('email_verify', { email: U.email, code: $('code').value }); U.verifying = false; paintHeader(); if (S.account && S.account.setup_done === true) { S.prefs.setup_done = true; closeSetup(); } else go('volume'); }
      catch (err) { U.verifying = false; alertIn($('codeErr'), err); paintStep(); }
      return;
    }
    if (name === 'talk') { await savePrefs({ display_name: myName() }); }
    if (name === 'curious') { const other = $('eatsOther').value.trim(); await savePrefs({ eats: U.eats.concat(other ? [other] : []) }); }
    if (name === 'source' && U.src) await savePrefs({ heard_from: U.src });
    if (name === 'lang') await savePrefs({ language: U.lang });
    if (name === 'done') {
      await savePrefs({ setup_done: true, onboarded: true });
      closeSetup();
      call('hide').catch(() => {});
      return;
    }
    go(ORDER[U.i + 1]);
  });
  $('sBack').addEventListener('click', () => { let i = U.i - 1; if (ORDER[i] === 'code') i--; go(ORDER[Math.max(0, i)]); });
  // ---------- Make Chrome fast: close Chrome, copy the profiles, reopen it ----------
  function chromeSteps(n) {
    ['ch1', 'ch2', 'ch3'].forEach((id, i) => { $(id).className = 'cl' + (n === i + 1 ? ' work' : (n > i + 1 ? ' done' : '')); });
  }
  $('chromeGo').addEventListener('click', () => {
    U.chrome = 'busy'; U.chStep = 1; chromeSteps(1);
    $('chromeAsk').hidden = true;
    $('chromeStat').textContent = 'working\u2026';
    call('chrome_fast_setup').catch((e) => { U.chrome = ''; $('chromeAsk').hidden = false; alertIn($('chromeStat'), e); });
    paintStep();
  });
  on('chrome_step', (p) => {
    const n = (p && p.step) || 0;
    if (n === 0) {
      U.chrome = ''; chromeSteps(0); $('chromeAsk').hidden = false;
      $('chromeStat').textContent = 'That didn\u2019t finish: ' + ((p && p.error) || 'unknown problem') + '. Try again, or skip and use normal Chrome.';
    } else {
      U.chStep = n; chromeSteps(n);
      if (n >= 4) { U.chrome = 'fast'; $('chromeStat').textContent = 'fast chrome is on \u2713'; call('snapshot').then(apply).catch(() => {}); }
    }
    paintStep();
  });
  $('chromeSkip').addEventListener('click', () => { U.chrome = 'skip'; call('chrome_fast_skip').catch(() => {}); go('drive'); });

  // ---------- volume check ----------
  function paintVol() {
    const v = U.vol || 0;
    $('volH').textContent = U.volFail ? 'Turn your sound on.' : (v ? 'Much better.' : 'Your volume is at zero.');
    $('volSub').textContent = U.volFail ? 'I couldn\u2019t read your volume. Make sure your speakers are on, then carry on.'
      : (v ? 'You\u2019ll hear me now. I keep it short, promise.' : 'You\u2019d see me talking and hear nothing. One click fixes it before we start.');
    $('volBar').style.width = v + '%'; $('volPct').textContent = v + '%';
    $('volWave').setAttribute('fill', v ? '#E2703F' : '#474547');
    $('volSet').hidden = !!v || U.volFail;
  }
  async function readVol() {
    try { const r = await call('volume'); U.vol = (r && r.pct) || 0; U.volFail = false; }
    catch (e) { U.volFail = true; }
    paintVol(); paintStep();
  }
  function startVolume() { readVol(); clearInterval(U.volT); U.volT = setInterval(() => { if (ORDER[U.i] === 'volume') readVol(); else clearInterval(U.volT); }, 1500); }
  $('volSet').addEventListener('click', async () => {
    try { await call('volume_set', { pct: 50 }); } catch (e) {}
    readVol();
  });

  // ---------- "tell me out loud": Remy listens for a few seconds ----------
  async function hear(btn, lbl, secs) {
    btn.classList.add('busy'); btn.classList.remove('ok'); lbl.textContent = 'Listening\u2026';
    try { const r = await call('hear', { seconds: secs }); return String((r && r.text) || '').trim(); }
    catch (e) { return ''; }
    finally { btn.classList.remove('busy'); }
  }
  function nameFrom(text) {
    let t = text.replace(/[.,!?]/g, ' ').replace(/\s+/g, ' ').trim();
    t = t.replace(/^(hey |hi |ok |okay )?remy\b\s*/i, '');
    const m = t.match(/(?:my name is|my name's|i am|i'm|call me|it's|this is)\s+([A-Za-z\u00C0-\u024F'-]+(?:\s+[A-Za-z\u00C0-\u024F'-]+)?)/i);
    let n = m ? m[1] : (t.split(' ').length <= 2 ? t : '');
    n = n.split(' ').slice(0, 2).filter((w) => !/^(and|please|thanks|thank|you)$/i.test(w)).join(' ');
    return n.replace(/\b\w/g, (c) => c.toUpperCase()).slice(0, 40);
  }
  $('talkGo').addEventListener('click', async () => {
    if ($('talkGo').classList.contains('busy')) return;
    $('talkStat').textContent = 'speaking\u2026';
    const text = await hear($('talkGo'), $('talkLbl'), 4);
    const n = nameFrom(text);
    if (n) {
      $('name').value = n; nice();
      $('talkGo').classList.add('ok'); $('talkLbl').textContent = 'Heard you \u2713';
      $('talkStat').textContent = 'that\u2019s it. That\u2019s the whole trick.';
    } else {
      $('talkLbl').textContent = 'Try again';
      $('talkStat').textContent = text ? 'I heard "' + text + '" but no name. Say "Remy, my name is \u2026", or type it below.' : 'I didn\u2019t catch that. Try again, or type your name below.';
    }
    paintStep();
  });
  const EAT_WORDS = { mail: /e-?mail|inbox|mail/i, res: /research|reading|search|study|studying/i, sheet: /spreadsheet|excel|sheet|data|numbers/i, vid: /video|editing|premiere|capcut|youtube/i,
    des: /design|canva|figma|photoshop/i, code: /cod(e|ing)|programming|developer|develop/i, adm: /admin|form|paperwork|document|invoice/i, soc: /social|instagram|tiktok|twitter|facebook|linkedin|posting/i };
  $('curSay').addEventListener('click', async () => {
    if ($('curSay').classList.contains('busy')) return;
    const text = await hear($('curSay'), $('curLbl'), 5);
    const hit = Object.keys(EAT_WORDS).filter((k) => EAT_WORDS[k].test(text));
    hit.forEach((k) => { if (!U.eats.includes(k)) U.eats.push(k); });
    qa('#eats button').forEach((b) => b.classList.toggle('on', U.eats.includes(b.dataset.k)));
    if (!hit.length && text) $('eatsOther').value = text.slice(0, 80);
    $('curLbl').textContent = (hit.length || text) ? 'Got it \u2713' : 'Try again';
    if (hit.length || text) $('curSay').classList.add('ok');
    paintStep();
  });

  // ---------- drive demo: Remy types three tips into a Notepad ----------
  const TIPS = ['One task at a time.', 'Take real breaks.', 'Write tomorrow\u2019s list tonight.'];
  const DR = [[150, 20], [300, 52], [330, 102], [330, 150], [40, 250]];
  function paintDrive() {
    const n = U.drN || [0, 0, 0];
    ['dr1', 'dr2', 'dr3'].forEach((id, i) => {
      const done = n[i] >= TIPS[i].length;
      $(id).className = 'nl' + (done ? ' done' : '');
      $(id).lastElementChild.innerHTML = esc(TIPS[i].slice(0, n[i]) || 'New item') + (i === 2 && !done ? '<i class="caret2"></i>' : '');
    });
    const at = U.drive === 3 ? DR[4] : (U.drive ? DR[Math.min(3, n.filter((x) => x > 0).length)] : DR[0]);
    $('drHand').style.transform = 'translate(' + at[0] + 'px,' + at[1] + 'px)';
    const b = $('driveGo');
    b.classList.toggle('busy', U.drive === 1 || U.drive === 2); b.classList.toggle('ok', U.drive === 3);
    $('driveLbl').textContent = U.drive === 3 ? 'Done in 4 seconds \u2713' : (U.drive ? 'Remy is typing\u2026' : 'Show me');
    $('driveStat').textContent = U.drive === 3 ? 'move your mouse any time to take over' : (U.drive ? 'driving notepad\u2026' : 'waiting for you\u2026');
  }
  function resetDrive() { if (U.drive !== 3) { clearTimeout(U.drT); U.drive = 0; U.drN = [0, 0, 0]; } paintDrive(); }
  $('driveGo').addEventListener('click', () => {
    if (U.drive === 1 || U.drive === 2) return;
    U.drive = 1; U.drN = [0, 0, 0]; paintDrive();
    let line = 0, n = 0;
    const tick = () => {
      if (ORDER[U.i] !== 'drive') return;
      if (line > 2) { U.drive = 3; paintDrive(); paintStep(); return; }
      n++; U.drN[line] = n; paintDrive();
      if (n >= TIPS[line].length) { line++; n = 0; U.drT = setTimeout(tick, 380); } else U.drT = setTimeout(tick, 38);
    };
    U.drT = setTimeout(() => { U.drive = 2; tick(); }, 600);
  });
  $('eatsOther').addEventListener('input', paintStep);

  async function savePrefs(draft) {
    Object.assign(S.prefs, draft);
    try { await call('prefs', { draft }); } catch (e) {}
  }

  // ---------- mic check (the window's own microphone access, only on this screen) ----------
  function buildBars() { $('bars').innerHTML = Array.from({ length: 18 }, () => '<span></span>').join(''); }
  buildBars();
  async function startMic() {
    $('micStat').textContent = 'Opening your microphone…';
    $('bars').className = 'bars';
    try {
      const want = U.micId ? { deviceId: { exact: U.micId } } : {};
      const stream = await navigator.mediaDevices.getUserMedia({ audio: Object.assign({ echoCancellation: true, noiseSuppression: true }, want) });
      listMics();
      const ctx = new (window.AudioContext || window.webkitAudioContext)();
      const an = ctx.createAnalyser(); an.fftSize = 512;
      ctx.createMediaStreamSource(stream).connect(an);
      const buf = new Uint8Array(an.fftSize);
      const bars = qa('#bars span');
      let heard = 0;
      U.mic = { stream, ctx, raf: 0 };
      $('micStat').textContent = 'Listening… say anything.';
      const loop = () => {
        an.getByteTimeDomainData(buf);
        let sum = 0; for (let i = 0; i < buf.length; i++) { const v = (buf[i] - 128) / 128; sum += v * v; }
        const rms = Math.sqrt(sum / buf.length);
        bars.forEach((b, i) => { const k = 0.55 + 0.45 * Math.sin((Date.now() / 140) + i * 0.9); b.style.height = Math.max(14, Math.min(76, 14 + rms * 900 * k)) + 'px'; });
        if (rms > 0.04) heard++;
        if (heard > 12 && !$('bars').classList.contains('done')) { $('bars').className = 'bars done'; $('micStat').textContent = 'Got you. Your mic works.'; U.micOk = true; paintStep(); }
        else if (heard > 0 && !$('bars').classList.contains('done')) $('bars').className = 'bars live';
        U.mic.raf = requestAnimationFrame(loop);
      };
      loop();
    } catch (e) {
      // The window can't open the mic (Windows privacy settings): say how to fix it. Remy's own
      // listening doesn't depend on this window, so carrying on is allowed.
      U.micFail = true;
      $('micStat').textContent = 'This window couldn\u2019t open your microphone. Check Settings > Privacy > Microphone, or carry on: Remy listens on his own.';
      paintStep();
    }
  }
  // The microphone list (names as Windows shows them). Remy's own listening uses the same one.
  async function listMics() {
    try {
      const all = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'audioinput' && d.deviceId !== 'default' && d.deviceId !== 'communications');
      const cur = S.prefs.mic || '';
      $('micPick').innerHTML = '<option value="">System default</option>' + all.map((d) => '<option value="' + esc(d.deviceId) + '"' + (d.label === cur ? ' selected' : '') + '>' + esc(d.label || 'Microphone') + '</option>').join('');
    } catch (e) {}
  }
  $('micPick').addEventListener('change', async () => {
    const o = $('micPick').selectedOptions[0];
    U.micId = $('micPick').value; U.micOk = false;
    await savePrefs({ mic: U.micId ? o.textContent : '' });
    stopMic(); startMic(); paintStep();
  });
  function stopMic() {
    if (!U.mic) return;
    cancelAnimationFrame(U.mic.raf);
    try { U.mic.stream.getTracks().forEach((t) => t.stop()); } catch (e) {}
    try { U.mic.ctx.close(); } catch (e) {}
    U.mic = null;
  }

  // =================== Tandem's events ===================
  function apply(snap) {
    if (!snap) return;
    S.snap = snap;
    S.prefs = snap.prefs || {};
    S.mode = snap.mode || 'drive';
    S.voice = snap.voice_active !== false;
    if (snap.account) S.account = snap.account;
    paintHeader();
    if (S.tab === 'set') paintSettings(); else paintMic();
  }
  on('settings', apply);
  on('account', (a) => {
    const was = signedIn();
    S.account = a || {};
    paintHeader();
    if (!$('setup').hidden) {
      paintStep();
      // Signed in with Google in the browser: carry on.
      // Setup was already finished on this account (another PC, or before reinstalling): skip it.
      if (signedIn() && S.account.setup_done === true && (ORDER[U.i] === 'hello' || ORDER[U.i] === 'signin' || ORDER[U.i] === 'code')) { S.prefs.setup_done = true; closeSetup(); }
      else if (!was && signedIn() && (ORDER[U.i] === 'signin' || ORDER[U.i] === 'code')) go('volume');
    } else if (was && !signedIn()) openSetup('signin');
    // The account says setup isn't finished: show it, whatever this PC remembered.
    else if (signedIn() && S.account.setup_done === false) { S.prefs.setup_done = false; openSetup('volume'); }
  });
  on('navigate', (p) => {
    const t = p.tab;
    if (t === 'setup' || t === 'signin') { if (!signedIn()) openSetup($('setup').hidden ? 'hello' : ORDER[U.i]); return; }
    if (!$('setup').hidden) return;
    showTab({ agents: 'agents', saved: 'saved', memory: 'saved', settings: 'set', set: 'set' }[t] || 'chat');
  });

  async function boot() {
    try { apply(await call('snapshot')); } catch (e) {}
    try { S.account = await call('account'); } catch (e) {}
    paintHeader();
    paintMic();
    if (!signedIn()) openSetup('hello');
    else if (!setupFinished()) openSetup('volume');
    else { $('panel').hidden = false; showTab('chat'); }
  }
  boot();
})();
