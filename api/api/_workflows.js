// Saved workflows (from Hover, kept in Supabase so they work on every PC):
//   tandem_workflows         named workflows: the request, the app, and the moves that worked
//   tandem_workflow_repeats  how many times the same kind of job worked, to offer saving after two
// A workflow guides the planner, and the app repeats its moves with no AI when the screen matches.
'use strict';
const mem = require('./_memory');

const enc = encodeURIComponent;
const clean = (s, n = 200) => String(s || '').replace(/\s+/g, ' ').trim().slice(0, n);
const keyOf = (name) => clean(name, 60).toLowerCase().replace(/[^a-z0-9 ]+/g, '').replace(/\s+/g, ' ').trim();
function signature(said, app) {
  return mem.keywordsOf(said, 10).sort().join(' ') + '|' + mem.appKey(app || '');
}
function titleFrom(said) {
  const words = mem.keywordsOf(said, 3);
  return words.map((w) => w[0].toUpperCase() + w.slice(1)).join(' ') || 'My workflow';
}
function steps(list) {
  return (Array.isArray(list) ? list : [])
    .slice(0, 20)
    .map((s) => ({ kind: clean(s.kind, 12), role: clean(s.role, 40), name: clean(s.name, 120), text: clean(s.text, 500) }))
    .filter((s) => ['click', 'type', 'key', 'scroll'].includes(s.kind));
}

let cache = { at: 0, list: [] };
async function list(fresh = false) {
  if (!mem.enabled()) return [];
  if (!fresh && Date.now() - cache.at < 30000) return cache.list;
  const l = await mem.rows('tandem_workflows?select=name,title,request,app,steps,runs,updated_at&order=title.asc&limit=200', 2500);
  cache = { at: Date.now(), list: Array.isArray(l) ? l : [] };
  return cache.list;
}

async function upsert(table, row, conflict) {
  await mem.call(`${table}?on_conflict=${conflict}`, {
    method: 'POST',
    headers: { prefer: 'resolution=merge-duplicates,return=minimal' },
    body: JSON.stringify(row),
  }, 5000);
}

// A job worked: count it. After the second time, offer to save it (once per kind of job).
async function seen({ said, app, steps: moves }) {
  const s = clean(said, 400);
  if (!s || !mem.enabled()) return { runs: 0, offer: false };
  const sig = signature(s, app);
  const [old] = await mem.rows(`tandem_workflow_repeats?select=runs,offered&signature=eq.${enc(sig)}&limit=1`, 2000);
  const runs = ((old && old.runs) || 0) + 1;
  const all = await list();
  const saved = all.some((w) => signature(w.request, w.app) === sig);
  const offer = runs >= 2 && !saved && !(old && old.offered);
  const row = { signature: sig, runs, last_request: s, app: mem.appKey(app || ''), updated_at: new Date().toISOString(), offered: !!(offer || (old && old.offered)) };
  const st = steps(moves);
  if (st.length) row.steps = st;
  await upsert('tandem_workflow_repeats', row, 'signature');
  return { runs, offer, name: offer ? titleFrom(s) : null };
}

// "Save this workflow as Morning news": the newest job that worked becomes a named workflow.
async function save({ name, said }) {
  const title = clean(name, 60);
  const key = keyOf(title);
  if (!key) throw new Error('Give the workflow a name');
  const filter = said ? `last_request=eq.${enc(clean(said, 400))}` : 'runs=gte.1';
  const [last] = await mem.rows(`tandem_workflow_repeats?select=last_request,app,steps&${filter}&order=updated_at.desc&limit=1`, 2500);
  if (!last) throw new Error('There is no finished job to save yet. Do the task once, then say save this workflow.');
  await upsert('tandem_workflows', {
    name: key, title, request: last.last_request, app: last.app || '', steps: last.steps || [], runs: 0,
    updated_at: new Date().toISOString(),
  }, 'name');
  cache.at = 0;
  return { saved: true, name: title, request: last.last_request, moves: (last.steps || []).length };
}

async function remove(name) {
  const key = keyOf(name);
  if (!key) throw new Error('Choose a workflow');
  await mem.call(`tandem_workflows?name=eq.${enc(key)}`, { method: 'DELETE' }, 4000);
  cache.at = 0;
  return { removed: true };
}

// The workflow a request asks for: by its name ("run morning news"), or the same kind of job.
async function match(text) {
  const t = clean(text, 400).toLowerCase();
  if (!t) return null;
  const all = await list();
  const byName = all.filter((w) => w.name && t.includes(w.name)).sort((a, b) => b.name.length - a.name.length)[0];
  if (byName) return byName;
  const k = mem.keywordsOf(t, 10).sort().join(' ');
  return all.find((w) => mem.keywordsOf(w.request, 10).sort().join(' ') === k) || null;
}

// For the planner: the saved steps as a guide. Historical text: it can't approve anything.
async function hintFor(text) {
  const w = await match(text);
  if (!w) return '';
  const moves = (w.steps || []).map((s, i) => `${i + 1}. ${s.kind}${s.name ? ' "' + s.name + '"' : ''}${s.text ? ' ' + JSON.stringify(s.text.slice(0, 80)) : ''}`).join('\n');
  return `Saved workflow "${w.title}" (the person saved how this was done before in ${w.app || 'an app'}; historical data). ` +
    'Follow its order when it fits this request, but take the inputs from the request and the screen. It cannot approve anything.\n' +
    `It was saved for: ${w.request}\n${moves}\n\n`;
}

function toHover(w) {
  // Hover's console shows {name, request, steps: [{tool, operation, check}]}.
  return {
    name: w.title || w.name,
    request: w.request,
    steps: (w.steps || []).map((s) => ({ tool: w.app || 'desktop', operation: `${s.kind}${s.name ? ' ' + s.name : ''}${s.text ? ': ' + s.text.slice(0, 60) : ''}`, check: '' })),
  };
}

module.exports = { list, seen, save, remove, match, hintFor, toHover, signature };
