// Accounts for the public app. Every request from the public app carries the person's own
// sign-in (a Supabase access token, "authorization: Bearer ..."), never a shared key. This file
// checks that sign-in with Supabase, looks up the person's plan, and enforces the daily limit of
// the free plan (Mortal: 2 hours of Remy working a day, TANDEM_FREE_SECONDS to change it).
//
// Needs SUPABASE_URL, SUPABASE_ANON_KEY and SUPABASE_SERVICE_KEY on Vercel, and the tables from
// supabase-accounts.sql. The admin app still uses x-tandem-key (see _lib.js).
'use strict';

const seen = new Map(); // access token -> { user, at }
const plans = new Map(); // user id -> { plan, used, day, at }

function cfg() {
  const base = String(process.env.SUPABASE_URL || '').trim().replace(/\/+$/, '');
  const anon = process.env.SUPABASE_ANON_KEY || '';
  const service = process.env.SUPABASE_SERVICE_KEY || '';
  return { base, anon, service, ready: !!(base && anon && service) };
}

function today() {
  return new Date().toISOString().slice(0, 10);
}

function limitSeconds() {
  const n = Number(process.env.TANDEM_FREE_SECONDS || 7200);
  return Number.isFinite(n) && n > 0 ? n : 7200;
}

function bearer(req) {
  const h = String(req.headers.authorization || '');
  return h.toLowerCase().startsWith('bearer ') ? h.slice(7).trim() : '';
}

/** The signed-in person for an access token, or null. Cached for a few minutes. */
async function userFor(token) {
  const c = cfg();
  if (!token || !c.ready) return null;
  const hit = seen.get(token);
  if (hit && Date.now() - hit.at < 5 * 60 * 1000) return hit.user;
  const r = await fetch(`${c.base}/auth/v1/user`, { headers: { apikey: c.anon, authorization: `Bearer ${token}` } });
  if (!r.ok) return null;
  const u = await r.json();
  if (!u || !u.id) return null;
  const user = { id: u.id, email: u.email || '' };
  if (seen.size > 5000) seen.clear();
  seen.set(token, { user, at: Date.now() });
  return user;
}

async function rest(path, opts) {
  const c = cfg();
  const r = await fetch(`${c.base}/rest/v1/${path}`, {
    ...opts,
    headers: { apikey: c.service, authorization: `Bearer ${c.service}`, 'content-type': 'application/json', ...((opts && opts.headers) || {}) },
  });
  if (!r.ok) throw new Error(`accounts store said ${r.status}`);
  const t = await r.text();
  return t ? JSON.parse(t) : null;
}

/** The person's plan and what they used today. Cached for 30 seconds. */
async function standing(user, fresh) {
  const day = today();
  const hit = plans.get(user.id);
  if (!fresh && hit && hit.day === day && Date.now() - hit.at < 30 * 1000) return hit;
  const [acct, use] = await Promise.all([
    rest(`tandem_accounts?user_id=eq.${user.id}&select=plan`),
    rest(`tandem_usage?user_id=eq.${user.id}&day=eq.${day}&select=seconds`),
  ]);
  const plan = (acct && acct[0] && acct[0].plan) || 'mortal';
  const used = (use && use[0] && Number(use[0].seconds)) || 0;
  const s = { plan, used, day, at: Date.now(), limit: plan === 'mortal' ? limitSeconds() : 0 };
  plans.set(user.id, s);
  return s;
}

/** Adds working time for today and returns the new total. */
async function addUsage(user, seconds) {
  const out = await rest('rpc/tandem_add_usage', {
    method: 'POST',
    body: JSON.stringify({ p_user: user.id, p_day: today(), p_seconds: Math.round(seconds) }),
  });
  plans.delete(user.id);
  return Number(out) || 0;
}

/**
 * Checks a request from the public app. Returns { ok: true, user, plan } or
 * { ok: false, code, error, reason }.
 */
async function check(req, opts) {
  const c = cfg();
  if (!c.ready) return { ok: false, code: 503, error: 'Sign-in is not set up on the server yet.', reason: 'setup' };
  const token = bearer(req);
  if (!token) return { ok: false, code: 401, error: 'Sign in to use Tandem.', reason: 'signed_out' };
  let user;
  try {
    user = await userFor(token);
  } catch (e) {
    return { ok: false, code: 503, error: 'Sign-in could not be checked. Try again in a moment.', reason: 'setup' };
  }
  if (!user) return { ok: false, code: 401, error: 'Your sign-in has expired. Sign in again.', reason: 'signed_out' };
  let s;
  try {
    s = await standing(user);
  } catch (e) {
    return { ok: false, code: 503, error: 'Your plan could not be checked. Try again in a moment.', reason: 'setup' };
  }
  if (!(opts && opts.skipLimit) && s.limit && s.used >= s.limit) {
    return { ok: false, code: 402, error: 'You have used today\u2019s free time. Upgrade to keep going.', reason: 'limit' };
  }
  return { ok: true, user, plan: s.plan, used: s.used, limit: s.limit };
}

module.exports = { check, userFor, standing, addUsage, rest, cfg, bearer, limitSeconds };
