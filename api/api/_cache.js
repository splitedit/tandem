// A small shared cache in Supabase (table tandem_cache) for work that repeats: web searches and page reads.
// Vercel functions keep no memory between calls, so a table is the one place every call can look.
//   cached(kind, input, ttlSeconds, fn, ok)
//     kind  short label, e.g. 'search' or 'page'
//     input anything JSON-like that makes the call unique; it is hashed into the key
//     fn    the real work, run only when nothing fresh is saved
//     ok    optional (result) => boolean: only results that pass are saved (default: any object)
// It can never break a call: with no Supabase keys, TANDEM_NO_CACHE=1, a slow or failing database, it
// simply runs fn. Each call logs one line, CACHE hit <kind> or CACHE miss <kind>, to measure what it saves.
'use strict';
const crypto = require('crypto');

function config() {
  if (String(process.env.TANDEM_NO_CACHE || '') === '1') return null;
  const base = String(process.env.SUPABASE_URL || '').trim().replace(/\/+$/, '');
  const key = String(process.env.SUPABASE_SERVICE_KEY || '').trim();
  return base && key ? { base, key } : null;
}

async function rest(c, path, init, ms) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), ms);
  try {
    const r = await fetch(`${c.base}/rest/v1/${path}`, {
      ...init,
      signal: ctl.signal,
      headers: { apikey: c.key, authorization: `Bearer ${c.key}`, 'content-type': 'application/json', ...(init.headers || {}) },
    });
    if (!r.ok) throw new Error(`Supabase said ${r.status}: ${(await r.text()).slice(0, 120)}`);
    return r;
  } finally {
    clearTimeout(timer);
  }
}

function keyOf(kind, input) {
  const h = crypto.createHash('sha256').update(kind + '\n' + JSON.stringify(input)).digest('hex').slice(0, 40);
  return `${kind}:${h}`;
}

async function cached(kind, input, ttlSeconds, fn, ok) {
  const c = config();
  if (!c) return fn();
  const key = keyOf(kind, input);
  try {
    const now = new Date().toISOString();
    const r = await rest(c, `tandem_cache?key=eq.${encodeURIComponent(key)}&expires_at=gt.${encodeURIComponent(now)}&select=value&limit=1`, { method: 'GET' }, 800);
    const rows = await r.json();
    if (Array.isArray(rows) && rows[0] && rows[0].value != null) {
      console.log('CACHE hit ' + kind);
      return rows[0].value;
    }
  } catch (e) {
    console.log('CACHE read failed (' + kind + '): ' + ((e && e.message) || e));
  }
  console.log('CACHE miss ' + kind);
  const result = await fn();
  const good = typeof ok === 'function' ? ok(result) : result != null && typeof result === 'object';
  if (good) {
    try {
      await rest(c, 'tandem_cache?on_conflict=key', {
        method: 'POST',
        headers: { prefer: 'resolution=merge-duplicates,return=minimal' },
        body: JSON.stringify({ key, kind, value: result, expires_at: new Date(Date.now() + ttlSeconds * 1000).toISOString() }),
      }, 1500);
    } catch (e) {
      console.log('CACHE write failed (' + kind + '): ' + ((e && e.message) || e));
    }
  }
  return result;
}

module.exports = { cached };
