// Shared helpers for Tandem's server. Keys live here as environment variables:
//   TANDEM_KEY          the shared key the desktop app sends (x-tandem-key)
//   ANTHROPIC_API_KEY   for planning and agent steps
//   DEEPGRAM_API_KEY    for speech to text
//   PLAN_MODEL          default claude-sonnet-5-5 (plans the job, reads the screenshot)
//   STEP_MODEL          default claude-haiku-5-5 (fast, cheap: one action per step)
'use strict';

function allowed(req, res) {
  const want = process.env.TANDEM_KEY || '';
  if (!want || req.headers['x-tandem-key'] !== want) {
    res.statusCode = 401;
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ error: 'not allowed' }));
    return false;
  }
  if (req.method !== 'POST') {
    res.statusCode = 405;
    res.end();
    return false;
  }
  return true;
}

function readRaw(req, limit) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    req.on('data', (c) => {
      size += c.length;
      if (size > limit) {
        reject(new Error('too large'));
        req.destroy();
        return;
      }
      chunks.push(c);
    });
    req.on('end', () => resolve(Buffer.concat(chunks)));
    req.on('error', reject);
  });
}

async function readJson(req) {
  if (req.body && typeof req.body === 'object' && !Buffer.isBuffer(req.body)) return req.body;
  const raw = await readRaw(req, 12 * 1024 * 1024);
  return raw.length ? JSON.parse(raw.toString('utf8')) : {};
}

function send(res, code, obj) {
  res.statusCode = code;
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify(obj));
}

// One Claude call that must answer with a single JSON object. The system prompt is cached,
// so repeated agent steps only pay full price for what changed.
async function claudeJson({ model, system, content, maxTokens }) {
  const r = await fetch('https://api.anthropic.com/v1/messages', {
    method: 'POST',
    headers: {
      'x-api-key': process.env.ANTHROPIC_API_KEY || '',
      'anthropic-version': '2023-06-01',
      'content-type': 'application/json',
    },
    body: JSON.stringify({
      model,
      max_tokens: maxTokens || 800,
      system: [{ type: 'text', text: system, cache_control: { type: 'ephemeral' } }],
      messages: [{ role: 'user', content }],
    }),
  });
  const j = await r.json();
  if (!r.ok) throw new Error('model error ' + r.status + ': ' + JSON.stringify(j).slice(0, 300));
  const text = (j.content || []).filter((b) => b.type === 'text').map((b) => b.text).join('');
  const a = text.indexOf('{');
  const b = text.lastIndexOf('}');
  if (a < 0 || b < a) throw new Error('model did not answer in JSON');
  return JSON.parse(text.slice(a, b + 1));
}

function imageBlock(b64) {
  return { type: 'image', source: { type: 'base64', media_type: 'image/jpeg', data: b64 } };
}

module.exports = { allowed, readRaw, readJson, send, claudeJson, imageBlock };
