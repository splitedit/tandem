// Tandem's memory, kept in Supabase (see api/supabase.sql for the tables).
//   tandem_runs         one row per finished agent run (raw history), with its status and rating
//   tandem_steps        one row per action an agent took
//   tandem_tasks        the agents of a job and each agent's own checklist (pending, active, done)
//   tandem_notes        research notes, one row per source read, so a stopped research can resume
//   tandem_apps         every app Tandem has worked in, and how often
//   tandem_playbooks    reusable "how this is done in this app" flows, learned from runs and lookups
//   tandem_corrections  what the person said went wrong, and their fix
// Needs SUPABASE_URL and SUPABASE_SERVICE_KEY (the service_role key) in Vercel. Without them,
// everything here quietly does nothing.
'use strict';

function config() {
  const base = String(process.env.SUPABASE_URL || '').trim().replace(/\/+$/, '');
  const key = String(process.env.SUPABASE_SERVICE_KEY || '').trim();
  return base && key ? { base, key } : null;
}

function enabled() {
  return !!config();
}

async function call(path, init, ms) {
  const c = config();
  if (!c) return null;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), ms);
  try {
    let r;
    try {
      r = await fetch(`${c.base}/rest/v1/${path}`, {
        ...init,
        signal: ctl.signal,
        headers: { apikey: c.key, authorization: `Bearer ${c.key}`, 'content-type': 'application/json', ...(init.headers || {}) },
      });
    } catch (e) {
      if (ctl.signal.aborted) throw new Error(`Supabase did not answer within ${Math.round(ms / 1000)} s`);
      throw new Error(`Supabase connection failed: ${(e && e.message) || e}${e && e.cause ? ' (' + (e.cause.code || e.cause.message) + ')' : ''}`);
    }
    if (!r.ok) throw new Error(`Supabase said ${r.status}: ${(await r.text()).slice(0, 200)}`);
    return r;
  } finally {
    clearTimeout(timer);
  }
}

async function rows(path, ms = 1200) {
  const r = await call(path, { method: 'GET' }, ms);
  return r ? r.json() : [];
}

async function insert(table, row, ms = 6000, returning = false) {
  const r = await call(table, {
    method: 'POST',
    headers: { prefer: returning ? 'return=representation' : 'return=minimal' },
    body: JSON.stringify(row),
  }, ms);
  return returning && r ? r.json() : null;
}

async function patch(table, filter, row, ms = 6000) {
  await call(`${table}?${filter}`, { method: 'PATCH', headers: { prefer: 'return=minimal' }, body: JSON.stringify(row) }, ms);
}

async function rpc(name, args, ms = 4000) {
  await call(`rpc/${name}`, { method: 'POST', body: JSON.stringify(args) }, ms);
}

const short = (s, n) => String(s == null ? '' : s).replace(/\s+/g, ' ').trim().slice(0, n);
const nullable = (s, n) => (s == null || String(s).trim() === '' ? null : short(s, n));
const enc = encodeURIComponent;

// ---- words and app names, for matching playbooks and corrections without embeddings ----

const STOP = new Set(
  ('the a an and or but to of in on at for with from into onto by as is are was were be been it its this that these those ' +
    'my your our their me you we they he she him her them i please can could would should will just then now also there here ' +
    'what which who how when where why do does did done make made get got go going open opened use using some any all one ' +
    'new tab window app page thing things it\'s im i\'m about into than too very more most each every after before up down out')
    .split(/\s+/)
);

function keywordsOf(text, max = 12) {
  const out = [];
  for (const w of String(text || '').toLowerCase().split(/[^a-z0-9+#.]+/)) {
    const t = w.replace(/^\.+|\.+$/g, '');
    if (t.length < 3 || STOP.has(t) || /^\d+$/.test(t) || out.includes(t)) continue;
    out.push(t);
    if (out.length >= max) break;
  }
  return out;
}

const ALIASES = [
  [/google chrome|^chrome$|chrome/, 'chrome'],
  [/microsoft edge|^edge$/, 'edge'],
  [/firefox/, 'firefox'],
  [/brave/, 'brave'],
  [/notepad\+\+/, 'notepad++'],
  [/notepad/, 'notepad'],
  [/microsoft word|^word$|\bword\b/, 'word'],
  [/excel/, 'excel'],
  [/paint/, 'paint'],
  [/file explorer|^explorer$/, 'file explorer'],
];

// One stable short name per app ("Google Chrome", "Chrome" and "chrome" are all "chrome").
function appKey(s) {
  const t = String(s || '').toLowerCase().replace(/\s+/g, ' ').trim();
  for (const [re, name] of ALIASES) if (re.test(t)) return name;
  return t.slice(0, 60);
}

// A stable key for a research topic, so a stopped research on the same topic can resume.
function topicKey(topic) {
  return keywordsOf(String(topic || '').replace(/^\s*research:\s*/i, ''), 10).sort().join(' ');
}

// ---- runs ----

async function saveRun(run, extra = {}) {
  const steps = (Array.isArray(run.steps) ? run.steps : []).slice(-60).map((s) => short(s, 300));
  const status = ['done', 'failed', 'stopped'].includes(run.status) ? run.status : run.ok ? 'done' : 'failed';
  const row = {
    agent: short(run.agent, 80),
    window: short(run.window, 200),
    goal: short(run.goal, 2000),
    ok: !!run.ok,
    outcome: short(run.outcome, 600),
    steps,
    job_uid: nullable(run.job_uid, 80),
    run_uid: nullable(run.run_uid, 100),
    status,
    failed_step: Number.isFinite(Number(run.failed_step)) && status !== 'done' ? Math.round(Number(run.failed_step)) : null,
    mode: nullable(run.mode, 20),
    app: nullable(run.app ? appKey(run.app) : appKey(run.window), 60),
    playbook_ids: (Array.isArray(extra.playbook_ids) ? extra.playbook_ids : []).map(Number).filter(Number.isFinite),
    install_id: nullable(run.install_id, 80),
  };
  if (!row.goal) return false;
  await insert('tandem_runs', row);
  return true;
}

// The last few jobs as one line each, newest first. Never throws: no memory is better than a slow start.
async function recentRuns(n = 6) {
  try {
    const list = await rows(`tandem_runs?select=created_at,agent,goal,ok,status,rating,outcome&order=created_at.desc&limit=${n}`, 900);
    return list.map((x) => {
      const how =
        x.rating === 'good' ? 'WORKED (the person said good)'
          : x.rating === 'corrected' ? 'FAILED (the person corrected it)'
            : x.status === 'stopped' ? 'STOPPED by the person'
              : x.ok ? 'finished (not rated)' : 'FAILED';
      return `- ${how}: ${short(x.goal, 160)} (${short(x.outcome, 140)})`;
    });
  } catch (e) {
    console.log('memory read failed:', e.message || e);
    return [];
  }
}

async function runsOfJob(jobUid) {
  if (!jobUid) return [];
  return rows(`tandem_runs?select=id,run_uid,agent,app,goal,ok,status,outcome,failed_step,playbook_ids&job_uid=eq.${enc(jobUid)}&order=id.asc`, 3000);
}

// The newest run saved, for a correction given with no recent job (later, or after the app restarted).
// This install's own runs come first.
async function latestRun(installId) {
  const cols = 'select=id,run_uid,job_uid,agent,app,goal,ok,status,outcome,failed_step,playbook_ids&order=id.desc&limit=1';
  if (installId) {
    const mine = await rows(`tandem_runs?${cols}&install_id=eq.${enc(installId)}`, 3000);
    if (mine.length) return mine[0];
  }
  const any = await rows(`tandem_runs?${cols}`, 3000);
  return any[0] || null;
}

// ---- steps, tasks, notes, apps ----

async function logStep(s) {
  await insert('tandem_steps', {
    job_uid: nullable(s.job_uid, 80),
    run_uid: short(s.run_uid, 100) || 'unknown',
    agent: nullable(s.agent, 80),
    step_no: Math.max(0, Math.round(Number(s.step_no) || 0)),
    window_title: nullable(s.window_title, 300),
    url: nullable(s.url, 1000),
    screen_fp: nullable(s.screen_fp, 40),
    action: s.action && typeof s.action === 'object' ? s.action : {},
    result: nullable(s.result, 600),
    note: nullable(s.note, 300),
    install_id: nullable(s.install_id, 80),
  }, 4000);
}

// Replaces a run's task list (the agent's own row is position 0, its checklist 1, 2, ...).
async function saveTasks(t) {
  const runUid = short(t.run_uid, 100);
  const list = Array.isArray(t.tasks) ? t.tasks.slice(0, 20) : [];
  if (!runUid || !list.length) return;
  const now = new Date().toISOString();
  const body = list.map((x, i) => ({
    job_uid: nullable(t.job_uid, 80),
    run_uid: runUid,
    position: Number.isFinite(Number(x.position)) ? Math.round(Number(x.position)) : i,
    kind: x.kind === 'agent' ? 'agent' : 'subtask',
    title: short(x.title, 300) || 'task',
    status: ['pending', 'active', 'done', 'failed', 'skipped'].includes(x.status) ? x.status : 'pending',
    depends_on: nullable(x.depends_on, 80),
    result: nullable(x.result, 600),
    install_id: nullable(t.install_id, 80),
    updated_at: now,
  }));
  await call('tandem_tasks?on_conflict=run_uid,position', {
    method: 'POST',
    headers: { prefer: 'resolution=merge-duplicates,return=minimal' },
    body: JSON.stringify(body),
  }, 4000);
}

async function saveNote(n) {
  await insert('tandem_notes', {
    job_uid: nullable(n.job_uid, 80),
    run_uid: short(n.run_uid, 100) || 'unknown',
    agent: nullable(n.agent, 80),
    topic: nullable(n.topic, 500),
    topic_key: topicKey(n.topic) || 'none',
    url: nullable(n.url, 1000),
    title: nullable(n.title, 300),
    notes: (Array.isArray(n.notes) ? n.notes : []).slice(0, 8).map((x) => short(x, 300)),
    new_info: nullable(n.new_info, 10),
    install_id: nullable(n.install_id, 80),
  }, 4000);
}

// Notes from the latest research on the same topic in the last day, when that research did not
// finish (stopped with Esc, failed, or ran out of time). Finished research starts fresh.
async function resumeNotes(topic) {
  const key = topicKey(topic);
  if (!key) return [];
  const since = new Date(Date.now() - 24 * 3600 * 1000).toISOString();
  const found = await rows(`tandem_notes?select=run_uid,url,title,notes,created_at&topic_key=eq.${enc(key)}&created_at=gte.${enc(since)}&order=created_at.desc&limit=40`, 2000);
  if (!found.length) return [];
  const runUid = found[0].run_uid;
  const run = await rows(`tandem_runs?select=status,ok&run_uid=eq.${enc(runUid)}&limit=1`, 1500);
  if (run.length && run[0].status === 'done') return [];
  return found.filter((x) => x.run_uid === runUid).reverse().map((x) => ({ url: x.url || '', title: x.title || '', notes: Array.isArray(x.notes) ? x.notes : [] }));
}

async function touchApp(a) {
  const kind = ['browser', 'native', 'web'].includes(a.kind) ? a.kind : 'native';
  const name = kind === 'web' ? short(a.name, 120).toLowerCase() : appKey(a.name);
  if (!name) return;
  await rpc('tandem_touch_app', { p_name: name, p_window: nullable(a.window, 200), p_kind: kind, p_install: nullable(a.install_id, 80) });
}

// ---- playbooks ----

const ageDays = (t) => (t ? Math.max(0, (Date.now() - new Date(t).getTime()) / 86400000) : 365);

// Playbooks that match an app and a goal, best first. Confidence counts most; a playbook that has not
// worked for a long time fades; one that failed far more often than it worked is left out.
async function findPlaybooks({ app, text, n = 3, minConfidence = 0.25, lookupsToo = true }) {
  try {
    const kw = keywordsOf(text, 12);
    const key = app ? appKey(app) : '';
    if (!key && !kw.length) return [];
    const cols = 'select=id,app,task_type,title,keywords,steps,tips,pitfalls,source,success_count,fail_count,confidence,updated_at,last_success_at';
    const [byApp, byWords] = await Promise.all([
      key ? rows(`tandem_playbooks?${cols}&app=eq.${enc(key)}&order=confidence.desc&limit=25`, 1200).catch(() => []) : [],
      kw.length ? rows(`tandem_playbooks?${cols}&keywords=ov.${enc('{' + kw.map((k) => '"' + k.replace(/"/g, '') + '"').join(',') + '}')}&order=confidence.desc&limit=25`, 1200).catch(() => []) : [],
    ]);
    const seen = new Set();
    const list = [...byApp, ...byWords].filter((p) => !seen.has(p.id) && seen.add(p.id));
    const scored = [];
    for (const p of list) {
      if (!lookupsToo && p.source === 'lookup') continue;
      if (Number(p.confidence) < minConfidence) continue;
      if (Number(p.fail_count) >= Number(p.success_count) + 3) continue;
      const pk = Array.isArray(p.keywords) ? p.keywords : [];
      const overlap = kw.filter((k) => pk.includes(k)).length;
      const sameApp = key && p.app === key;
      if (!overlap && !(sameApp && kw.some((k) => String(p.task_type || '').includes(k)))) continue;
      const fade = p.source === 'manual' ? 1 : Math.max(0.3, Math.pow(0.5, ageDays(p.last_success_at || p.updated_at) / 60));
      const score = (overlap / Math.max(1, Math.min(kw.length, pk.length || 1)) + (sameApp ? 0.5 : 0)) * Number(p.confidence) * fade;
      if (score > 0.12) scored.push({ ...p, score });
    }
    return scored.sort((a, b) => b.score - a.score).slice(0, n);
  } catch (e) {
    console.log('playbook read failed:', e.message || e);
    return [];
  }
}

// Corrections the person gave that are not yet verified as fixed, matching an app or a goal.
async function findCorrections({ app, text, n = 3 }) {
  try {
    const key = app ? appKey(app) : '';
    const kw = keywordsOf(text, 12);
    const list = await rows('tandem_corrections?select=id,app,task_type,goal,what_went_wrong,fix,status&status=in.(open,fixed)&fix=not.is.null&order=created_at.desc&limit=60', 1200);
    const scored = [];
    for (const c of list) {
      const ck = keywordsOf(`${c.goal || ''} ${c.task_type || ''} ${c.fix || ''}`, 20);
      const overlap = kw.filter((k) => ck.includes(k)).length;
      const sameApp = key && c.app === key;
      if (!sameApp && overlap < 2) continue;
      scored.push({ ...c, score: overlap + (sameApp ? 2 : 0) });
    }
    return scored.sort((a, b) => b.score - a.score).slice(0, n);
  } catch (e) {
    console.log('corrections read failed:', e.message || e);
    return [];
  }
}

const list = (a, n) => (Array.isArray(a) ? a : []).map((x) => short(x, 200)).filter(Boolean).slice(0, n);
const union = (a, b, n) => {
  const out = [];
  for (const x of [...list(a, 50), ...list(b, 50)]) if (!out.some((y) => y.toLowerCase() === x.toLowerCase())) out.push(x);
  return out.slice(0, n);
};

// Adds what a run or a lookup taught to the playbook for (app, task type), creating it if needed.
// Never raises confidence: only the person saying "good" does that (see ratePlaybooks).
async function upsertPlaybook(p) {
  const app = p.app_is_web ? short(p.app, 120).toLowerCase() : appKey(p.app);
  const taskType = short(p.task_type, 80).toLowerCase();
  if (!app || !taskType) return null;
  const found = await rows(`tandem_playbooks?select=id,steps,tips,pitfalls,keywords,confidence&app=eq.${enc(app)}&task_type=eq.${enc(taskType)}&limit=1`, 2000);
  const now = new Date().toISOString();
  if (found.length) {
    const old = found[0];
    const keepOld = Array.isArray(old.steps) && old.steps.length && (Number(old.confidence) >= 0.6 || !p.ok);
    await patch('tandem_playbooks', `id=eq.${old.id}`, {
      title: nullable(p.title, 200) || undefined,
      steps: keepOld ? old.steps : list(p.steps, 10),
      tips: union(old.tips, p.tips, 6),
      pitfalls: union(p.pitfalls, old.pitfalls, 6),
      keywords: union(old.keywords, p.keywords, 16).map((k) => k.toLowerCase()),
      last_used_at: now,
      updated_at: now,
    });
    return old.id;
  }
  const made = await insert('tandem_playbooks', {
    app,
    task_type: taskType,
    title: nullable(p.title, 200),
    keywords: list(p.keywords, 16).map((k) => k.toLowerCase()),
    steps: list(p.steps, 10),
    tips: list(p.tips, 6),
    pitfalls: list(p.pitfalls, 6),
    source: p.source === 'lookup' ? 'lookup' : 'run',
    last_used_at: now,
    install_id: nullable(p.install_id, 80),
  }, 4000, true);
  return made && made[0] ? made[0].id : null;
}

async function addPitfall(id, text) {
  if (!id || !text) return;
  const found = await rows(`tandem_playbooks?select=pitfalls&id=eq.${Number(id)}&limit=1`, 2000);
  if (!found.length) return;
  await patch('tandem_playbooks', `id=eq.${Number(id)}`, { pitfalls: union([text], found[0].pitfalls, 6), updated_at: new Date().toISOString() });
}

async function ratePlaybooks(ids, success) {
  const clean = [...new Set((ids || []).map(Number).filter((x) => Number.isFinite(x) && x > 0))];
  if (!clean.length) return;
  await rpc('tandem_rate_playbooks', { p_ids: clean, p_success: !!success });
}

// ---- corrections ----

async function addCorrection(c) {
  await insert('tandem_corrections', {
    job_uid: nullable(c.job_uid, 80),
    run_uid: nullable(c.run_uid, 100),
    app: nullable(c.app ? appKey(c.app) : null, 60),
    task_type: nullable(c.task_type, 80),
    step_no: Number.isFinite(Number(c.step_no)) ? Math.round(Number(c.step_no)) : null,
    goal: nullable(c.goal, 1000),
    what_went_wrong: short(c.what_went_wrong, 600) || 'failed, reason unknown',
    fix: nullable(c.fix, 800),
    playbook_id: Number.isFinite(Number(c.playbook_id)) && Number(c.playbook_id) > 0 ? Number(c.playbook_id) : null,
    install_id: nullable(c.install_id, 80),
  }, 4000);
}

// The newest correction of a job that still has no fix ("failed, reason unknown"), if any.
async function openUnknownCorrection(jobUid) {
  if (!jobUid) return null;
  const found = await rows(`tandem_corrections?select=id,playbook_id&job_uid=eq.${enc(jobUid)}&fix=is.null&order=id.desc&limit=1`, 2000);
  return found[0] || null;
}

// ---- app knowledge, shared by every install (Phase 5) ----

const KEY_RE = /^(ctrl|alt|shift|tab|space|home|end|up|down|left|right|f([1-9]|1[0-2])|[a-z0-9])(\+(ctrl|alt|shift|tab|space|home|end|up|down|left|right|f([1-9]|1[0-2])|[a-z0-9])){0,3}$/;
const RISKY = /save|delete|remove|close|exit|quit|print|send|publish|share|upload|clear|discard|revert|replace all|format|erase|sign|log ?out|install|buy|pay|restart|shut|empty|reset|overwrite|export|import|new window|cut/i;
const lines = (v, max, len) => (Array.isArray(v) ? v : []).map((s) => short(s, len)).filter(Boolean).slice(0, max);

// What is known about an app: the row for this version and language, or the newest for the same app
// and language. Counts the use.
async function getAppKnowledge({ app, version, lang }) {
  const a = short(app, 80).toLowerCase();
  if (!a) return null;
  const l = short(lang, 20);
  const v = short(version, 40);
  const found = await rows(`tandem_app_knowledge?select=id,app,version,lang,items,help,shortcuts,updated_at&app=eq.${enc(a)}&lang=eq.${enc(l)}&order=updated_at.desc&limit=5`, 1500);
  const hit = found.find((r) => r.version === v) || found[0] || null;
  if (!hit) return null;
  rpc('tandem_used_app_knowledge', { p_id: hit.id }).catch(() => {});
  return { app: hit.app, version: hit.version, lang: hit.lang, same_version: hit.version === v, items: hit.items || [], help: hit.help || [], shortcuts: hit.shortcuts || [] };
}

// Saves what a PC learned about an app for everyone. Only short menu-like lines and plain, safe
// shortcuts are kept; help lines are only written when there are some, so a later save without them
// keeps the ones already there.
async function putAppKnowledge(k) {
  const app = short(k.app, 80).toLowerCase();
  if (!app) return;
  const row = {
    app,
    version: short(k.version, 40),
    lang: short(k.lang, 20),
    updated_at: new Date().toISOString(),
    learned_by: nullable(k.install_id, 80),
  };
  const items = lines(k.items, 200, 120);
  if (items.length) row.items = items;
  const help = lines(k.help, 12, 240);
  if (help.length) row.help = help;
  const cuts = (Array.isArray(k.shortcuts) ? k.shortcuts : [])
    .map((s) => ({ say: short(s && s.say, 40).toLowerCase(), keys: short(s && s.keys, 30).toLowerCase() }))
    .filter((s) => s.say && /^[a-z0-9' ]+$/.test(s.say) && !RISKY.test(s.say) && KEY_RE.test(s.keys))
    .slice(0, 60);
  if (cuts.length) row.shortcuts = cuts;
  if (!row.items && !row.help && !row.shortcuts) return;
  await call('tandem_app_knowledge?on_conflict=app,version,lang', {
    method: 'POST',
    headers: { prefer: 'resolution=merge-duplicates,return=minimal' },
    body: JSON.stringify(row),
  }, 5000);
}

module.exports = {
  call, rows, insert,
  getAppKnowledge, putAppKnowledge,
  enabled, short, keywordsOf, appKey, topicKey,
  saveRun, recentRuns, runsOfJob, latestRun, patch,
  logStep, saveTasks, saveNote, resumeNotes, touchApp,
  findPlaybooks, findCorrections, upsertPlaybook, addPitfall, ratePlaybooks,
  addCorrection, openUnknownCorrection,
};
