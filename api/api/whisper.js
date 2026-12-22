// POST audio/wav -> {"text": "..."}: the careful final listen, with Whisper on Groq. The app sends
// each stretch of speech here after the live words, because Whisper gets names and unusual words
// ("Remy", "jollof rice") right more often. Needs GROQ_API_KEY on Vercel; without it the app keeps
// the live words. WHISPER_MODEL can name another Groq Whisper model (default whisper-large-v3).
'use strict';
const { allowed, readRaw, send } = require('./_lib');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  require('./_meter').flat('transcribe');
  const key = process.env.GROQ_API_KEY || '';
  if (!key) return send(res, 503, { error: 'GROQ_API_KEY is not set on the server' });
  try {
    const wav = await readRaw(req, 8 * 1024 * 1024);
    const prompt = String(req.headers['x-tandem-prompt'] || '').slice(0, 600);
    const form = new FormData();
    form.append('file', new Blob([wav], { type: 'audio/wav' }), 'speech.wav');
    form.append('model', process.env.WHISPER_MODEL || 'whisper-large-v3');
    form.append('language', 'en');
    form.append('temperature', '0');
    form.append('response_format', 'json');
    if (prompt) form.append('prompt', prompt);
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), 8000);
    let r;
    try {
      r = await fetch('https://api.groq.com/openai/v1/audio/transcriptions', {
        method: 'POST',
        headers: { authorization: 'Bearer ' + key },
        body: form,
        signal: ctl.signal,
      });
    } finally {
      clearTimeout(timer);
    }
    const j = await r.json().catch(() => ({}));
    if (!r.ok) {
      const why = String((j.error && j.error.message) || '').slice(0, 160);
      return send(res, 502, { error: 'Whisper error ' + r.status + (why ? ': ' + why : '') });
    }
    send(res, 200, { text: String(j.text || '').trim() });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

module.exports.config = { api: { bodyParser: false } };

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
