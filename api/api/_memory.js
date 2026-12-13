// Tandem's memory: every finished job is saved to a Supabase table, and the planner reads the
// latest ones back so it can repeat something ("do that again") and stop trying a way that failed.
// Needs SUPABASE_URL and SUPABASE_SERVICE_KEY (the service_role key) in Vercel. Without them,
// everything here quietly does nothing.
'use strict';

const TABLE = 'tandem_runs';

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
    const r = await fetch(`${c.base}/rest/v1/${path}`, {
      ...init,
      signal: ctl.signal,
      headers: { apikey: c.key, authorization: `Bearer ${c.key}`, 'content-type': 'application/json', ...(init.headers || {}) },
    });
    if (!r.ok) throw new Error(`Supabase said ${r.status}: ${(await r.text()).slice(0, 200)}`);
    return r;
  } finally {
    clearTimeout(timer);
  }
}

const short = (s, n) => String(s == null ? '' : s).replace(/\s+/g, ' ').trim().slice(0, n);

async function saveRun(run) {
  const row = {
    agent: short(run.agent, 80),
    window: short(run.window, 200),
    goal: short(run.goal, 2000),
    ok: !!run.ok,
    outcome: short(run.outcome, 600),
    steps: (Array.isArray(run.steps) ? run.steps : []).slice(-60).map((s) => short(s, 300)),
  };
  if (!row.goal) return false;
  await call(TABLE, { method: 'POST', headers: { prefer: 'return=minimal' }, body: JSON.stringify(row) }, 6000);
  return true;
}

// The last few jobs as one line each, newest first. Never throws: no memory is better than a slow start.
async function recentRuns(n = 6) {
  try {
    const r = await call(`${TABLE}?select=created_at,agent,goal,ok,outcome&order=created_at.desc&limit=${n}`, { method: 'GET' }, 900);
    if (!r) return [];
    const rows = await r.json();
    return rows.map((x) => `- ${x.ok ? 'worked' : 'FAILED'}: ${short(x.goal, 160)} (${short(x.outcome, 140)})`);
  } catch (e) {
    console.log('memory read failed:', e.message || e);
    return [];
  }
}

module.exports = { enabled, saveRun, recentRuns };
