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
    // The bar shows what is left of today's budget.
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
    $('chromeState').textContent = fast ? 'On · C:\\ChromeDebug' : 'Off · Chrome is driven by looking at it (slower)';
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
  $('chromeBtn').addEventListener('click', () => { call('chrome_setup').catch(() => {}); $('chromeState').textContent = 'Setting up: follow the pointer in Chrome…'; });
  $('upgrade').addEventListener('click', () => call('open_site', { page: 'plans' }).catch(() => {}));
  $('signOut').addEventListener('click', async () => { try { await call('sign_out'); } catch (e) {} openSetup('signin'); });
  qa('[data-site]').forEach((b) => b.addEventListener('click', () => call('open_site', { page: b.dataset.site }).catch(() => {})));

  // =================== setup ===================
  const ORDER = ['hello', 'signin', 'code', 'mic', 'talk', 'curious', 'source', 'lang', 'chrome', 'charge', 'plans', 'done'];
  const EATS = [['mail', 'Emails'], ['res', 'Research'], ['sheet', 'Spreadsheets'], ['vid', 'Video editing'], ['des', 'Design'], ['code', 'Coding'], ['adm', 'Admin and forms'], ['soc', 'Social media']];
  const SRC = [['yt', 'YouTube'], ['tt', 'TikTok'], ['x', 'X'], ['ig', 'Instagram'], ['li', 'LinkedIn'], ['rd', 'Reddit'], ['gpt', 'ChatGPT'], ['cl', 'Claude'], ['gg', 'Google'], ['fr', 'A friend'], ['ot', 'Somewhere else']];
  const LANGS = [['auto', 'Auto-detect', 'Any language you speak'], ['en', 'English'], ['es', 'Español'], ['fr', 'Français'], ['de', 'Deutsch'], ['pt', 'Português'], ['it', 'Italiano'], ['nl', 'Nederlands'], ['pl', 'Polski'], ['tr', 'Türkçe'], ['ru', 'Русский'], ['uk', 'Українська'], ['ar', 'العربية'], ['hi', 'हिन्दी'], ['bn', 'বাংলা'], ['zh', '中文'], ['ja', '日本語'], ['ko', '한국어'], ['id', 'Bahasa Indonesia'], ['vi', 'Tiếng Việt'], ['th', 'ไทย'], ['sw', 'Kiswahili']];
  // Every setup screen needs its task done before Continue works (nothing is picked for you).
  const U = { i: 0, email: '', eats: [], src: '', lang: '', plan: '', chrome: '', micOk: false, micFail: false, faces: false, mic: null };

  $('dots').innerHTML = ORDER.map(() => '<span></span>').join('');
  $('google').innerHTML = ICON.google + 'Continue with Google';
  $('eats').innerHTML = EATS.map(([k, l]) => '<button type="button" data-k="' + k + '">' + l + '</button>').join('');
  $('src').innerHTML = SRC.map(([k, l]) => '<button type="button" data-k="' + k + '">' + l + '</button>').join('');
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
    go(ORDER.indexOf(at) >= 0 ? at : (signedIn() ? 'mic' : 'hello'));
  }
  function closeSetup() {
    stopMic();
    $('setup').hidden = true; $('panel').hidden = false;
    showTab(S.tab || 'chat');
  }
  function go(name) {
    if (name !== 'mic') stopMic();
    U.i = Math.max(0, ORDER.indexOf(name));
    qa('.scr').forEach((s) => s.classList.toggle('on', s.dataset.s === name));
    if (name === 'mic') startMic();
    if (name === 'signin') { $('signErr').textContent = ''; setTimeout(() => $('email').focus(), 60); }
    if (name === 'code') { $('emailShown').textContent = U.email; $('code').value = ''; $('codeErr').textContent = ''; setTimeout(() => $('code').focus(), 60); }
    if (name === 'talk') { if (!$('name').value) $('name').value = S.prefs.display_name || S.account.name || ''; nice(); setTimeout(() => $('name').focus(), 60); }
    if (name === 'curious') $('dealName').textContent = 'So, ' + (myName() || 'friend') + '. Here\u2019s my deal.';
    if (name === 'lang') paintLangs();
    if (name === 'chrome') { const f = S.snap && S.snap.chrome_fast; $('chromeStat').textContent = f ? 'Chrome is already fast. Nothing to do.' : ''; $('chromeAsk').hidden = !!f; }
    if (name === 'done') $('doneH').innerHTML = 'You\u2019re set, <span class="o">' + esc(myName() || 'friend') + '</span><span class="o">.</span>';
    paintStep();
  }
  function myName() { return ($('name').value || S.prefs.display_name || S.account.name || '').trim(); }
  function nice() { const v = $('name').value.trim(); $('nice').hidden = !v; $('nice').textContent = 'Nice to meet you, ' + v + '.'; }
  $('name').addEventListener('input', () => { nice(); paintStep(); });

  function paintStep() {
    const name = ORDER[U.i];
    qa('#dots span').forEach((d, i) => { d.className = i === U.i ? 'on' : i < U.i ? 'past' : ''; });
    $('dots').setAttribute('aria-label', 'Step ' + (U.i + 1) + ' of ' + ORDER.length);
    const back = U.i > 0 && name !== 'done' && !(signedIn() && ORDER[U.i - 1] === 'code') && !(signedIn() && name === 'mic');
    $('sBack').classList.toggle('hide', !back);
    $('sSkip').classList.add('hide');
    const labels = { hello: 'Let\u2019s go', signin: U.sending ? 'Sending your code\u2026' : 'Continue with email', code: 'Verify', mic: 'It works', talk: 'Continue', chrome: 'Continue', plans: 'Start free', done: 'Start using Tandem' };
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
    if (name === 'chrome') off = !(U.chrome === 'skip' || (S.snap && S.snap.chrome_fast));
    if (name === 'plans') off = !U.plan;
    if (name === 'plans' && U.plan && U.plan !== 'mortal') $('sNext').textContent = 'Continue';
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
    if (name === 'hello') return go(signedIn() ? 'mic' : 'signin');
    if (name === 'signin') {
      U.email = $('email').value.trim();
      if (await sendCode()) go('code');
      return;
    }
    if (name === 'code') {
      U.verifying = true; paintStep(); $('codeErr').textContent = ''; $('codeErr').style.color = '';
      try { S.account = await call('email_verify', { email: U.email, code: $('code').value }); U.verifying = false; paintHeader(); go('mic'); }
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
  $('chromeGo').addEventListener('click', () => {
    U.chrome = 'setup';
    call('chrome_setup').catch(() => {});
    $('chromeStat').textContent = 'Chrome is opening its settings page. Turn on the switch Remy points at. This screen moves on when Chrome is connected.';
    watchChrome();
    paintStep();
  });
  $('chromeSkip').addEventListener('click', () => { U.chrome = 'skip'; go('charge'); });
  // While Chrome is being set up, check every 2 s whether it is connected.
  function watchChrome() {
    clearInterval(U.chromeT);
    U.chromeT = setInterval(async () => {
      if (ORDER[U.i] !== 'chrome') { clearInterval(U.chromeT); return; }
      try { apply(await call('snapshot')); } catch (e) {}
      if (S.snap && S.snap.chrome_fast) { clearInterval(U.chromeT); $('chromeStat').textContent = 'Chrome is connected. Clicks in Chrome are fast now.'; paintStep(); }
    }, 2000);
  }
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
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } });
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
      if (!was && signedIn() && (ORDER[U.i] === 'signin' || ORDER[U.i] === 'code')) go('mic');
    } else if (was && !signedIn()) openSetup('signin');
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
    else if (!S.prefs.setup_done) openSetup('mic');
    else { $('panel').hidden = false; showTab('chat'); }
  }
  boot();
})();
