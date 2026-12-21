// Waitlists from the website (route=waitlist, served at /api/waitlist): POST { email, list }.
// Saves to the Supabase table `waitlist` (see supabase-waitlist.sql). One row per email and list.
'use strict';

function send(res, code, body) {
  res.statusCode = code;
  res.setHeader('content-type', 'application/json; charset=utf-8');
  res.setHeader('cache-control', 'no-store');
  res.end(JSON.stringify(body));
}

async function readBody(req) {
  if (req.body && typeof req.body === 'object') return req.body;
  if (typeof req.body === 'string') return JSON.parse(req.body || '{}');
  const chunks = [];
  for await (const c of req) chunks.push(c);
  return JSON.parse(Buffer.concat(chunks).toString('utf8') || '{}');
}

module.exports = async (req, res) => {
  if (req.method !== 'POST') return send(res, 405, { ok: false, error: 'Use POST.' });
  let body;
  try { body = await readBody(req); } catch (e) { return send(res, 400, { ok: false, error: 'That didn\u2019t look right.' }); }
  const email = String(body.email || '').trim().toLowerCase();
  const list = String(body.list || 'mac').slice(0, 40);
  if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(email) || email.length > 200) return send(res, 400, { ok: false, error: 'Type a real email address.' });
  const url = process.env.SUPABASE_URL, key = process.env.SUPABASE_SERVICE_KEY;
  if (!url || !key) return send(res, 503, { ok: false, error: 'The waitlist isn\u2019t open yet.' });
  const r = await fetch(`${url}/rest/v1/waitlist?on_conflict=email,list`, {
    method: 'POST',
    headers: { apikey: key, authorization: `Bearer ${key}`, 'content-type': 'application/json', prefer: 'resolution=ignore-duplicates,return=minimal' },
    body: JSON.stringify({ email, list }),
  });
  if (!r.ok && r.status !== 409) return send(res, 502, { ok: false, error: 'That didn\u2019t work. Try again later.' });
  return send(res, 200, { ok: true });
};
