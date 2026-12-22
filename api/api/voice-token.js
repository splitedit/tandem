// POST -> {"token": "..."}: a short-lived Deepgram key so the app can stream your voice live
// (words arrive while you are still talking) without the real key ever being on the PC.
'use strict';
const { allowed, send } = require('./_lib');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    const r = await fetch('https://api.deepgram.com/v1/auth/grant', {
      method: 'POST',
      headers: { authorization: 'Token ' + (process.env.DEEPGRAM_API_KEY || ''), 'content-type': 'application/json' },
      body: JSON.stringify({ ttl_seconds: 60 }),
    });
    const j = await r.json().catch(() => ({}));
    if (!process.env.DEEPGRAM_API_KEY) return send(res, 502, { error: 'DEEPGRAM_API_KEY is not set on the server' });
    if (!r.ok || !j.access_token) {
      // Say what Deepgram said, so a missing permission is obvious (the key needs Member role or higher).
      const why = String(j.err_msg || j.message || j.error || '').slice(0, 160);
      return send(res, 502, { error: 'Deepgram refused the token request (' + r.status + (why ? ': ' + why : '') + ')' });
    }
    send(res, 200, { token: j.access_token, expires_in: j.expires_in || 30 });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
