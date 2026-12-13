// POST -> {"token": "..."}: a short-lived Deepgram key so the app can stream your voice live
// (words arrive while you are still talking) without the real key ever being on the PC.
'use strict';
const { allowed, send } = require('./_lib');

module.exports = async (req, res) => {
  if (!allowed(req, res)) return;
  try {
    const r = await fetch('https://api.deepgram.com/v1/auth/grant', {
      method: 'POST',
      headers: { authorization: 'Token ' + (process.env.DEEPGRAM_API_KEY || ''), 'content-type': 'application/json' },
      body: JSON.stringify({ ttl_seconds: 60 }),
    });
    const j = await r.json().catch(() => ({}));
    if (!r.ok || !j.access_token) return send(res, 502, { error: 'speech service error ' + r.status });
    send(res, 200, { token: j.access_token, expires_in: j.expires_in || 30 });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
