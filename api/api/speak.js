// POST {text} -> raw 16-bit mono audio at 24 kHz, spoken by Deepgram Aura. Uses the same
// DEEPGRAM_API_KEY as live voice, so there is nothing new to set up. Set DEEPGRAM_TTS_MODEL to
// change the voice (default aura-2-thalia-en).
'use strict';
const { allowed, readJson, send, noDash } = require('./_lib');

module.exports = async (req, res) => {
  if (!allowed(req, res)) return;
  try {
    if (!process.env.DEEPGRAM_API_KEY) return send(res, 502, { error: 'DEEPGRAM_API_KEY is not set on the server' });
    const b = await readJson(req);
    const text = noDash(String(b.text || '')).replace(/\s+/g, ' ').trim().slice(0, 500);
    if (!text) return send(res, 400, { error: 'no text' });
    const model = process.env.DEEPGRAM_TTS_MODEL || 'aura-2-thalia-en';
    const r = await fetch(
      'https://api.deepgram.com/v1/speak?model=' + encodeURIComponent(model) + '&encoding=linear16&sample_rate=24000&container=none',
      {
        method: 'POST',
        headers: { authorization: 'Token ' + process.env.DEEPGRAM_API_KEY, 'content-type': 'application/json' },
        body: JSON.stringify({ text }),
      }
    );
    if (!r.ok) {
      const why = (await r.text().catch(() => '')).slice(0, 160);
      return send(res, 502, { error: 'Deepgram speech failed (' + r.status + (why ? ': ' + why : '') + ')' });
    }
    const buf = Buffer.from(await r.arrayBuffer());
    res.statusCode = 200;
    res.setHeader('content-type', 'application/octet-stream');
    res.setHeader('content-length', String(buf.length));
    res.end(buf);
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
