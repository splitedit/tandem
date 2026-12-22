// POST {text, voice?} -> raw 16-bit mono audio at 24 kHz, spoken by Deepgram.
// Env: DEEPGRAM_TTS_MODEL (e.g. flux-sienna-en), DEEPGRAM_TTS_SPEED (0.5-1.5),
// DEEPGRAM_TTS_EXPRESSIVITY (-2..2, Flux only). Defaults to aura-2-thalia-en on /v1/speak.
'use strict';
const { allowed, readJson, send, noDash } = require('./_lib');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    if (!process.env.DEEPGRAM_API_KEY) return send(res, 502, { error: 'DEEPGRAM_API_KEY is not set on the server' });
    const b = await readJson(req);
    const text = noDash(String(b.text || '')).replace(/\s+/g, ' ').trim().slice(0, 500);
    require('./_meter').flat('speak_per_1k_chars', text.length / 1000);
    if (!text) return send(res, 400, { error: 'no text' });

    // Remy's voice from Settings (warm, bright, calm, deep). The app only sends the word; which
    // speech voice that is stays here on the server.
    const VOICES = { warm: 'aura-2-helena-en', bright: 'aura-2-thalia-en', calm: 'aura-2-orion-en', deep: 'aura-2-zeus-en' };
    const model = VOICES[String(b.voice || '').toLowerCase()] || process.env.DEEPGRAM_TTS_MODEL || 'aura-2-thalia-en';
    const isFlux = model.startsWith('flux-');
    const params = new URLSearchParams({
      model,
      encoding: 'linear16',
      sample_rate: '24000',
      container: 'none',
    });

    if (isFlux) {
      const speed = Number(process.env.DEEPGRAM_TTS_SPEED);
      if (Number.isFinite(speed) && speed > 0) {
        params.set('speed', String(Math.min(1.5, Math.max(0.5, Math.round(speed * 20) / 20))));
      }
      const expr = parseInt(process.env.DEEPGRAM_TTS_EXPRESSIVITY, 10);
      if (Number.isFinite(expr)) {
        params.set('expressivity', String(Math.min(2, Math.max(-2, expr))));
      }
    }

    const base = isFlux ? 'https://api.deepgram.com/v2/speak' : 'https://api.deepgram.com/v1/speak';
    const r = await fetch(base + '?' + params.toString(), {
      method: 'POST',
      headers: { authorization: 'Token ' + process.env.DEEPGRAM_API_KEY, 'content-type': 'application/json' },
      body: JSON.stringify({ text }),
    });
    if (!r.ok) {
      const why = (await r.text().catch(() => '')).slice(0, 160);
      return send(res, 502, { error: 'Deepgram speech failed (' + r.status + (why ? ': ' + why : '') + ')' });
    }
    // Passed on piece by piece as Deepgram makes it, so the app starts playing the first words
    // while the rest is still being spoken into audio.
    res.statusCode = 200;
    res.setHeader('content-type', 'application/octet-stream');
    res.setHeader('cache-control', 'no-store');
    if (!r.body || typeof r.body.getReader !== 'function') {
      return res.end(Buffer.from(await r.arrayBuffer()));
    }
    const reader = r.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value && value.length) res.write(Buffer.from(value));
    }
    res.end();
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
