// Keeps the desktop app signed in (route=session, served at /api/session): POST { refresh_token }
// returns a fresh { access_token, refresh_token, expires_in, email, name, plan, used, limit }. The app
// sends its sign-in here instead of to Supabase, so it only ever knows Tandem's own server.
'use strict';

const auth = require('./_auth');

function send(res, code, body) {
  res.statusCode = code;
  res.setHeader('content-type', 'application/json; charset=utf-8');
  res.setHeader('cache-control', 'no-store');
  res.end(JSON.stringify(body));
}

async function body(req) {
  if (req.body && typeof req.body === 'object') return req.body;
  if (typeof req.body === 'string') return JSON.parse(req.body || '{}');
  const chunks = [];
  for await (const c of req) chunks.push(c);
  return JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
}

module.exports = async (req, res) => {
  if (req.method !== 'POST') return send(res, 405, { error: 'Use POST.' });
  const c = auth.cfg();
  if (!c.ready) return send(res, 503, { error: 'Sign-in is not set up on the server yet.' });
  let b;
  try { b = await body(req); } catch (e) { return send(res, 400, { error: 'Bad request.' }); }
  const refresh = String(b.refresh_token || '');
  if (!refresh) return send(res, 400, { error: 'Bad request.' });
  try {
    const r = await fetch(`${c.base}/auth/v1/token?grant_type=refresh_token`, {
      method: 'POST',
      headers: { apikey: c.anon, 'content-type': 'application/json' },
      body: JSON.stringify({ refresh_token: refresh }),
    });
    if (!r.ok) return send(res, 401, { error: 'Your sign-in has expired. Sign in again.', reason: 'signed_out' });
    const t = await r.json();
    const meta = (t.user && t.user.user_metadata) || {};
    const user = { id: t.user && t.user.id, email: (t.user && t.user.email) || '' };
    const name = String(meta.name || meta.full_name || '').trim().split(/\s+/)[0] || '';
    let s = { plan: 'mortal', used: 0, limit: auth.limitSeconds() };
    if (user.id) {
      try { s = await auth.standing(user, true); } catch (e) {}
    }
    return send(res, 200, {
      access_token: t.access_token, refresh_token: t.refresh_token, expires_in: t.expires_in,
      email: user.email, name, plan: s.plan, used: s.used, limit: s.limit,
    });
  } catch (e) {
    return send(res, 502, { error: 'That didn\u2019t work. Try again.' });
  }
};
