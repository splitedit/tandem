// Email sign-in from inside the desktop app (route=otp, served at /api/otp).
//   POST { email }        sends a 6-digit code to that address (makes the account if it's new)
//   POST { email, code }  checks the code and returns { refresh_token }, which the app then swaps
//                         for a session through /api/session, as it does after the website hand-off.
// The app talks only to Tandem's server, never to the accounts service directly.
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
  if (!c.ready) return send(res, 503, { error: 'Sign-in is being set up. Try again in a few minutes.' });
  let b;
  try { b = await body(req); } catch (e) { return send(res, 400, { error: 'Bad request.' }); }
  const email = String(b.email || '').trim().toLowerCase();
  if (!/^[^\s@]{1,64}@[^\s@]{1,190}\.[^\s@]{2,}$/.test(email)) return send(res, 400, { error: 'Enter a real email address.' });
  const code = String(b.code || '').replace(/\D/g, '');
  const headers = { apikey: c.anon, 'content-type': 'application/json' };
  try {
    if (!code) {
      const r = await fetch(`${c.base}/auth/v1/otp`, {
        method: 'POST', headers,
        body: JSON.stringify({ email, create_user: true }),
      });
      if (r.status === 429) return send(res, 429, { error: 'Too many codes asked for. Wait a minute, then try again.' });
      if (!r.ok) return send(res, 502, { error: 'Couldn\u2019t send the code. Check the address and try again.' });
      return send(res, 200, { sent: true });
    }
    if (code.length < 6 || code.length > 10) return send(res, 400, { error: 'Enter the whole code from the email.' });
    const r = await fetch(`${c.base}/auth/v1/verify`, {
      method: 'POST', headers,
      body: JSON.stringify({ type: 'email', email, token: code }),
    });
    if (!r.ok) return send(res, 401, { error: 'That code didn\u2019t work. Check the newest email, or send a new code.' });
    const t = await r.json();
    if (!t.refresh_token) return send(res, 401, { error: 'That code didn\u2019t work. Send a new code.' });
    const id = t.user && t.user.id;
    if (id) {
      try {
        await auth.rest('tandem_accounts?on_conflict=user_id', {
          method: 'POST',
          headers: { prefer: 'resolution=ignore-duplicates,return=minimal' },
          body: JSON.stringify({ user_id: id }),
        });
      } catch (e) {}
    }
    return send(res, 200, { refresh_token: t.refresh_token });
  } catch (e) {
    return send(res, 502, { error: 'That didn\u2019t work. Try again.' });
  }
};
