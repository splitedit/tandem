// POST audio/wav -> {"text": "..."} using Deepgram. The desktop app never sees the key.
'use strict';
const { allowed, readRaw, send } = require('./_lib');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  require('./_meter').flat('transcribe');
  try {
    const wav = await readRaw(req, 8 * 1024 * 1024);
    const r = await fetch('https://api.deepgram.com/v1/listen?model=nova-3&smart_format=true&punctuate=true', {
      method: 'POST',
      headers: { authorization: 'Token ' + (process.env.DEEPGRAM_API_KEY || ''), 'content-type': 'audio/wav' },
      body: wav,
    });
    const j = await r.json();
    if (!r.ok) return send(res, 502, { error: 'speech service error ' + r.status });
    const alt = (((j.results || {}).channels || [])[0] || {}).alternatives || [];
    send(res, 200, { text: (alt[0] && alt[0].transcript) || '' });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

module.exports.config = { api: { bodyParser: false } };

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
