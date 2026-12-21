// Hands a website sign-in to the desktop app (route=handoff, served at /api/handoff).
// The app makes a long random code, opens the sign-up page with ?device=<code>, and asks here
// every few seconds. After the person signs in, the page posts their session here under that
// code. The app collects it once; the row is deleted, and an uncollected one expires in 10 min.
// So nothing is passed through a link or a custom URL, and the app never talks to Supabase.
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

const CODE = /^[A-Za-z0-9_-]{32,128}$/;

module.exports = async (req, res) => {
  if (req.method !== 'POST') return send(res, 405, { error: 'Use POST.' });
  if (!auth.cfg().ready) return send(res, 503, { error: 'Sign-in is not set up on the server yet.' });
  let b;
  try { b = await body(req); } catch (e) { return send(res, 400, { error: 'Bad request.' }); }
  const device = String(b.device || '');
  if (!CODE.test(device)) return send(res, 400, { error: 'Bad device code.' });
  try {
    if (b.redeem) {
      // The app collecting: one time only, and only while fresh.
      const since = new Date(Date.now() - 10 * 60 * 1000).toISOString();
      const rows = await auth.rest(`tandem_handoff?device=eq.${device}&created_at=gte.${since}&select=refresh_token`, {
        method: 'DELETE',
        headers: { prefer: 'return=representation' },
      });
      if (!rows || !rows[0]) return send(res, 200, { waiting: true });
      return send(res, 200, { refresh_token: rows[0].refresh_token });
    }
    // The website giving: the person must be signed in, and the session must be theirs.
    const user = await auth.userFor(auth.bearer(req));
    const refresh = String(b.refresh_token || '');
    if (!user || !refresh) return send(res, 401, { error: 'Sign in first.' });
    await auth.rest('tandem_handoff?on_conflict=device', {
      method: 'POST',
      headers: { prefer: 'resolution=merge-duplicates,return=minimal' },
      body: JSON.stringify({ device, refresh_token: refresh, user_id: user.id, created_at: new Date().toISOString() }),
    });
    await auth.rest('tandem_accounts?on_conflict=user_id', {
      method: 'POST',
      headers: { prefer: 'resolution=ignore-duplicates,return=minimal' },
      body: JSON.stringify({ user_id: user.id }),
    });
    return send(res, 200, { ok: true });
  } catch (e) {
    return send(res, 502, { error: 'That didn\u2019t work. Try again.', detail: String(e.message || e) });
  }
};
