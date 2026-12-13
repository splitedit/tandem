// Shared helpers for Tandem's server. Everything is configured with Vercel environment variables:
//   TANDEM_KEY          the shared key the desktop app sends (x-tandem-key)
//   DEEPGRAM_API_KEY    speech to text
//   LLM_PROVIDER        deepseek (default) | anthropic | openai-compatible
//   DEEPSEEK_API_KEY    when LLM_PROVIDER=deepseek
//   ANTHROPIC_API_KEY   when LLM_PROVIDER=anthropic
//   LLM_API_KEY         when LLM_PROVIDER=openai-compatible (any OpenAI-style API)
//   LLM_BASE_URL        optional override of the chat completions base URL, e.g. https://api.deepseek.com
//   PLAN_MODEL          model that plans the job (default deepseek-flash / claude-sonnet-5-5)
//   STEP_MODEL          model that does one action per step (default deepseek-flash / claude-haiku-5-5)
//   LLM_EXTRA_BODY     optional JSON merged into the request, e.g. {"thinking":{"type":"disabled"}} to switch off
//                       a reasoning model's thinking (faster, and no empty answers)
//   LLM_VISION          true to send screenshots (default: only for anthropic). Leave off for text-only models.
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
  // The app sends this while you are still talking, so the function is awake and the
  // connection is open by the time the real request arrives.
  if (req.headers['x-warm']) {
    send(res, 200, { ok: true });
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

function provider() {
  return (process.env.LLM_PROVIDER || (process.env.ANTHROPIC_API_KEY && !process.env.DEEPSEEK_API_KEY ? 'anthropic' : 'deepseek')).toLowerCase();
}

function defaultModel(role) {
  if (provider() === 'anthropic') return role === 'plan' ? 'claude-sonnet-5-5' : 'claude-haiku-5-5';
  // deepseek-chat was retired in July 2026; deepseek-flash is the current fast model.
  return 'deepseek-flash';
}

function pickModel(role) {
  const v = role === 'plan' ? process.env.PLAN_MODEL : process.env.STEP_MODEL;
  return v || defaultModel(role);
}

function extractJson(text) {
  const a = text.indexOf('{');
  const b = text.lastIndexOf('}');
  if (a < 0 || b < a) throw new Error('model did not answer in JSON');
  return JSON.parse(text.slice(a, b + 1));
}

// One model call that must answer with a single JSON object. Works with Anthropic or any
// OpenAI-style API (DeepSeek by default). Pick the models with PLAN_MODEL and STEP_MODEL.
async function claudeJsonOnce({ model, system, content, maxTokens }) {
  const p = provider();
  if (p === 'anthropic') {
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
    return extractJson((j.content || []).filter((b) => b.type === 'text').map((b) => b.text).join(''));
  }

  // OpenAI-style chat completions (DeepSeek and others)
  const base = (process.env.LLM_BASE_URL || (p === 'deepseek' ? 'https://api.deepseek.com' : 'https://api.openai.com')).replace(/\/+$/, '');
  const key = process.env.LLM_API_KEY || (p === 'deepseek' ? process.env.DEEPSEEK_API_KEY : '') || '';
  const vision = String(process.env.LLM_VISION || '').toLowerCase() === 'true';
  const blocks = Array.isArray(content) ? content : [{ type: 'text', text: String(content) }];
  const parts = [];
  for (const b of blocks) {
    if (b.type === 'text') parts.push({ type: 'text', text: b.text });
    else if (b.type === 'image' && vision) parts.push({ type: 'image_url', image_url: { url: 'data:image/jpeg;base64,' + b.source.data } });
  }
  const userContent = vision ? parts : parts.map((x) => x.text).join('\n');
  const r = await fetch(base + '/chat/completions', {
    method: 'POST',
    headers: { authorization: 'Bearer ' + key, 'content-type': 'application/json' },
    body: JSON.stringify({
      model,
      max_tokens: maxTokens || 800,
      temperature: 0,
      response_format: { type: 'json_object' },
      ...extraBody(),
      messages: [
        { role: 'system', content: system + '\nRespond with a single valid JSON object only.' },
        { role: 'user', content: userContent },
      ],
    }),
  });
  const j = await r.json();
  if (!r.ok) throw new Error('model error ' + r.status + ': ' + JSON.stringify(j).slice(0, 300));
  const ch = (j.choices || [])[0] || {};
  const msg = ch.message || {};
  const raw = String(msg.content || '');
  try {
    return extractJson(raw);
  } catch (e) {
    if (msg.reasoning_content) {
      try { return extractJson(String(msg.reasoning_content)); } catch (_) { /* fall through */ }
    }
    throw new Error('model did not answer in JSON (finish: ' + (ch.finish_reason || '?') + ', ' + raw.length + ' chars)');
  }
}

// Replies use plain punctuation. Turns any em dash (and a spaced en dash) into a comma.
function noDash(s) {
  return String(s == null ? '' : s)
    .replace(/^\s*\u2014\s*/, '')
    .replace(/\s*\u2014\s*/g, ', ')
    .replace(/\s+\u2013\s+/g, ', ')
    .replace(/,\s*,/g, ',')
    .replace(/,\s*([.!?;:])/g, '$1');
}

function extraBody() {
  let user = {};
  try {
    user = JSON.parse(process.env.LLM_EXTRA_BODY || '{}');
  } catch (e) {
    user = {};
  }
  // DeepSeek models can "think" first, which burns the whole token budget and leaves an empty answer
  // ("finish: length, 0 chars") and makes every step slow. Thinking is off unless LLM_EXTRA_BODY says otherwise.
  const base = provider() === 'deepseek' ? { thinking: { type: 'disabled' } } : {};
  return { ...base, ...user };
}

// Reasoning models spend tokens thinking before they answer, so a small limit can leave an empty
// reply. Give every call extra room, and if it still comes back empty, retry once with much more.
async function claudeJson(opts) {
  const base = opts.maxTokens || 800;
  let lastErr;
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      return await claudeJsonOnce({ ...opts, maxTokens: base * (attempt === 0 ? 3 : 8) });
    } catch (e) {
      lastErr = e;
      if (!/did not answer in JSON|model error (5\d\d|429)/.test(String(e.message))) throw e;
    }
  }
  throw lastErr;
}

function imageBlock(b64) {
  return { type: 'image', source: { type: 'base64', media_type: 'image/jpeg', data: b64 } };
}

// Can the chosen AI see screenshots? (The app skips taking and uploading them when it can't.)
function visionOn() {
  return provider() === 'anthropic' || String(process.env.LLM_VISION || '').toLowerCase() === 'true';
}

module.exports = { allowed, readRaw, readJson, send, claudeJson, imageBlock, pickModel, noDash, visionOn };
