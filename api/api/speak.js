// POST {text} -> raw 16-bit mono audio at 24 kHz, spoken by Deepgram.
// Env: DEEPGRAM_TTS_MODEL (e.g. flux-sienna-en), DEEPGRAM_TTS_SPEED (0.5-1.5),
// DEEPGRAM_TTS_EXPRESSIVITY (-2..2, Flux only). Defaults to aura-2-thalia-en on /v1/speak.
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
    const buf = Buffer.from(await r.arrayBuffer());
    res.statusCode = 200;
    res.setHeader('content-type', 'application/octet-stream');
    res.setHeader('content-length', String(buf.length));
    res.end(buf);
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
