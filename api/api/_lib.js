// Shared helpers for Tandem's server. Everything is configured with Vercel environment variables:
//   TANDEM_KEY          the shared key the desktop app sends (x-tandem-key)
//   DEEPGRAM_API_KEY    speech to text
//   LIVE_VOICE_PROVIDER optional: gemini turns on live two-way voice (api/_live.js, also LIVE_VOICE_MODEL/KEY/NAME)
//   GOOGLE_API_KEY      optional: Google Decision 2 picks clicks and checks a job's last step (api/decide.js)
//   GROQ_API_KEY        optional: Whisper's careful final listen of each request (api/whisper.js)
//   LLM_PROVIDER        deepseek (default) | anthropic | openai-compatible
//   DEEPSEEK_API_KEY    when LLM_PROVIDER=deepseek
//   ANTHROPIC_API_KEY   when LLM_PROVIDER=anthropic
//   LLM_API_KEY         when LLM_PROVIDER=openai-compatible (any OpenAI-style API)
//   LLM_BASE_URL        optional override of the chat completions base URL, e.g. https://api.deepseek.com
//   PLAN_MODEL          model that plans the job (default deepseek-flash / claude-sonnet-5-5)
//   STEP_MODEL          model that does one action per step (default deepseek-flash / claude-haiku-5-5)
//   QUICK_MODEL         optional: a smaller, faster model for one simple move such as "click Sign in"
//   LLM_STREAM          false to switch off streamed answers (on by default: a step is acted on the moment
//                       its JSON is complete)
//   LLM_EXTRA_BODY     optional JSON merged into the request, e.g. {"thinking":{"type":"disabled"}} to switch off
//                       a reasoning model's thinking (faster, and no empty answers)
//   LLM_VISION          true to send screenshots (default: only for anthropic). Leave off for text-only models.
//   LLM_TIMEOUT_MS      longest wait for one model call before it is tried again (default 25000)
'use strict';

// Your own Claude or ChatGPT plan (from Hover): when the app sends x-tandem-llm: client, this server
// prepares each model request as usual but doesn't call a model. It answers 409 with the request; the
// app runs Claude Code or Codex on your PC, signed in with your plan, and sends the request again with
// the answers in __llm_answers, which are used in order.
const { AsyncLocalStorage } = require('async_hooks');
const meter = require('./_meter');
const clientLlm = new AsyncLocalStorage();

function clientAnswer(opts) {
  const c = clientLlm.getStore();
  if (!c) return undefined;
  if (c.used < c.answers.length) {
    const text = c.answers[c.used++];
    try {
      return extractJson(text);
    } catch (e) {
      const err = new Error('your Claude or ChatGPT plan did not answer in JSON');
      err.kind = 'client';
      throw err;
    }
  }
  const parts = Array.isArray(opts.content) ? opts.content : [{ type: 'text', text: String(opts.content || '') }];
  const text = parts.filter((p) => p && p.type === 'text').map((p) => p.text).join('\n\n');
  const img = parts.find((p) => p && p.type === 'image' && p.source && p.source.data);
  c.need = {
    system: String(opts.system || '') + JSON_NUDGE,
    text,
    image: img ? img.source.data : null,
    max_tokens: opts.maxTokens || 800,
  };
  const err = new Error('this step runs on your Claude or ChatGPT plan');
  err.kind = 'client';
  throw err;
}

// Who may use the server: a signed-in account from the public app (see _auth.js), or the admin
// app with the shared admin key (x-tandem-key = TANDEM_KEY). Only the admin app may answer model
// requests with its own plan (x-tandem-llm: client).
async function allowed(req, res, opts) {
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
  const want = process.env.TANDEM_KEY || '';
  if (want && req.headers['x-tandem-key'] === want) {
    req.tandem = { admin: true };
    if (req.headers['x-tandem-llm'] === 'client') clientLlm.enterWith({ answers: [], used: 0, need: null });
    return true;
  }
  const who = await require('./_auth').check(req, opts);
  if (!who.ok) {
    send(res, who.code, { error: who.error, reason: who.reason });
    return false;
  }
  req.tandem = { user: who.user, plan: who.plan };
  // Count what this request costs (AI calls, speech, lookups) and add it to the person's day just
  // before the answer goes out (a serverless function may stop as soon as it has answered).
  const m = meter.start();
  const end = res.end.bind(res);
  let ended = false;
  res.end = (...a) => {
    if (ended) return res;
    ended = true;
    if (m.cost > 0) {
      require('./_auth').addCost(who.user, m.cost).catch((e) => console.log('USAGE_SAVE_FAILED ' + ((e && e.message) || e))).finally(() => end(...a));
      return res;
    }
    return end(...a);
  };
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
  let b;
  if (req.body && typeof req.body === 'object' && !Buffer.isBuffer(req.body)) b = req.body;
  else {
    const raw = await readRaw(req, 12 * 1024 * 1024);
    b = raw.length ? JSON.parse(raw.toString('utf8')) : {};
  }
  const c = clientLlm.getStore();
  if (c && b && Array.isArray(b.__llm_answers)) c.answers = b.__llm_answers.map((a) => String(a)).slice(0, 8);
  if (b && typeof b === 'object') delete b.__llm_answers;
  return b;
}

function send(res, code, obj) {
  const c = clientLlm.getStore();
  if (c && c.need) {
    code = 409;
    obj = { llm_request: c.need };
  }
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
  // QUICK_MODEL (optional): a small, fast model for one simple move ("click Sign in"); without it the
  // step model is used.
  // With QUICK_PROVIDER=groq, QUICK_MODEL is a Groq model and never goes to the main provider.
  if (role === 'quick') return String(process.env.QUICK_PROVIDER || '').toLowerCase() === 'groq' ? pickModel('step') : process.env.QUICK_MODEL || pickModel('step');
  const v = role === 'plan' ? process.env.PLAN_MODEL : process.env.STEP_MODEL;
  return v || defaultModel(role);
}

function extractJson(text) {
  const a = text.indexOf('{');
  const b = text.lastIndexOf('}');
  if (a < 0 || b < a) throw new Error('model did not answer in JSON');
  return JSON.parse(text.slice(a, b + 1));
}

function providerName() {
  const p = provider();
  return p === 'anthropic' ? 'Anthropic' : p === 'deepseek' ? 'DeepSeek' : 'the AI model';
}

// An error that is worth trying again: the connection dropped, the call timed out, the provider is
// busy (429) or had a server error (5xx), or the model answered in prose instead of JSON.
class ModelError extends Error {
  constructor(message, kind, extra) {
    super(message);
    this.kind = kind; // network | timeout | busy | server | client | prose | empty
    Object.assign(this, extra || {});
  }
}

const JSON_NUDGE = '\nAnswer with one JSON object only: start with { and end with }. No words before or after it.';

async function post(url, headers, body, ms, model) {
  const t0 = Date.now();
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), ms);
  let r;
  try {
    r = await fetch(url, { method: 'POST', headers, body: JSON.stringify(body), signal: ctl.signal });
  } catch (e) {
    const cause = e && e.cause ? ' (' + (e.cause.code || e.cause.message || e.cause) + ')' : '';
    if (ctl.signal.aborted || (e && e.name === 'AbortError')) {
      throw new ModelError(`${providerName()} (${model}) did not answer within ${Math.round(ms / 1000)} s`, 'timeout');
    }
    throw new ModelError(`${providerName()} (${model}) connection failed: ${(e && e.message) || e}${cause}`, 'network');
  } finally {
    clearTimeout(timer);
  }
  let j = null;
  let text = '';
  try {
    text = await r.text();
    j = text ? JSON.parse(text) : {};
  } catch (e) {
    j = null;
  }
  if (!r.ok) {
    const kind = r.status === 429 ? 'busy' : r.status >= 500 ? 'server' : 'client';
    throw new ModelError(`${providerName()} (${model}) error ${r.status}: ${(j ? JSON.stringify(j) : text).slice(0, 300)}`, kind);
  }
  if (!j) throw new ModelError(`${providerName()} (${model}) sent back something that is not JSON: ${text.slice(0, 200)}`, 'server');
  logUsage(model, j, Date.now() - t0);
  return j;
}

// The first complete JSON object in `text` (braces counted outside strings), or null while it is
// still arriving.
function firstObject(text) {
  const a = text.indexOf('{');
  if (a < 0) return null;
  let depth = 0;
  let inStr = false;
  let esc = false;
  for (let i = a; i < text.length; i++) {
    const c = text[i];
    if (inStr) {
      if (esc) esc = false;
      else if (c === '\\') esc = true;
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') inStr = true;
    else if (c === '{') depth++;
    else if (c === '}') {
      depth--;
      if (depth === 0) return text.slice(a, i + 1);
    }
  }
  return null;
}

// Like post(), but streamed: the answer is read as it is written and the call is cut off the moment
// the JSON object is complete, so nothing waits for the model to wind down. Returns the raw text.
// How much text (and how many pictures) a request sends, for estimating what a streamed call cost.
function sentSize(body) {
  let chars = 0, images = 0;
  const walk = (v) => {
    if (typeof v === 'string') chars += v.length;
    else if (Array.isArray(v)) v.forEach(walk);
    else if (v && typeof v === 'object') {
      if (v.type === 'image' || v.type === 'image_url') { images++; return; }
      Object.values(v).forEach(walk);
    }
  };
  walk(body.system);
  walk(body.messages);
  return { chars, images };
}

async function postStream(url, headers, body, ms, model, anthropic) {
  const t0 = Date.now();
  const sent = sentSize(body);
  let charged = false;
  const charge = (outText) => {
    if (charged) return;
    charged = true;
    meter.estimate(model, sent.chars, String(outText || '').length, sent.images);
  };
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), ms);
  let r;
  try {
    r = await fetch(url, { method: 'POST', headers, body: JSON.stringify({ ...body, stream: true }), signal: ctl.signal });
  } catch (e) {
    clearTimeout(timer);
    if (ctl.signal.aborted || (e && e.name === 'AbortError')) throw new ModelError(`${providerName()} (${model}) did not answer within ${Math.round(ms / 1000)} s`, 'timeout');
    throw new ModelError(`${providerName()} (${model}) connection failed: ${(e && e.message) || e}`, 'network');
  }
  if (!r.ok || !r.body) {
    clearTimeout(timer);
    const t = await r.text().catch(() => '');
    const kind = r.status === 429 ? 'busy' : r.status >= 500 ? 'server' : 'client';
    throw new ModelError(`${providerName()} (${model}) error ${r.status}: ${t.slice(0, 300)}`, kind);
  }
  const dec = new TextDecoder();
  let buf = '';
  let out = '';
  let finish = null;
  try {
    for await (const chunk of r.body) {
      buf += dec.decode(chunk, { stream: true });
      let nl;
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (!line.startsWith('data:')) continue;
        const data = line.slice(5).trim();
        if (data === '[DONE]') continue;
        let ev;
        try { ev = JSON.parse(data); } catch (_) { continue; }
        if (anthropic) {
          if (ev.type === 'content_block_delta' && ev.delta && typeof ev.delta.text === 'string') out += ev.delta.text;
          if (ev.type === 'message_delta' && ev.delta && ev.delta.stop_reason) finish = ev.delta.stop_reason;
        } else {
          const ch = (ev.choices || [])[0] || {};
          if (ch.delta && typeof ch.delta.content === 'string') out += ch.delta.content;
          if (ch.finish_reason) finish = ch.finish_reason;
        }
      }
      const obj = firstObject(out);
      if (obj) {
        charge(out);
        ctl.abort();
        console.log('LLM_STREAM ' + JSON.stringify({ model, ms: Date.now() - t0, chars: obj.length, early: true }));
        return { raw: obj, finish: 'json_complete' };
      }
    }
  } catch (e) {
    if (!(ctl.signal.aborted && firstObject(out))) {
      if (ctl.signal.aborted) throw new ModelError(`${providerName()} (${model}) did not answer within ${Math.round(ms / 1000)} s`, 'timeout');
      throw new ModelError(`${providerName()} (${model}) stream broke: ${(e && e.message) || e}`, 'network');
    }
  } finally {
    clearTimeout(timer);
  }
  charge(out);
  return { raw: out, finish };
}

// One line per model call, so Vercel's logs show what each call cost and whether the prompt cache hit.
// Search the logs for LLM_USAGE. DeepSeek reports cache_hit / cache_miss (input tokens read from the
// cache vs not); Anthropic reports cache_read / cache_write. Missing fields are simply left out.
function logUsage(model, j, ms) {
  try {
    const u = j && j.usage;
    if (!u) return;
    meter.tokens(model, u.prompt_tokens != null ? u.prompt_tokens : (u.input_tokens || 0) + (u.cache_read_input_tokens || 0),
      u.completion_tokens != null ? u.completion_tokens : u.output_tokens, u.prompt_cache_hit_tokens || u.cache_read_input_tokens || 0);
    console.log('LLM_USAGE ' + JSON.stringify({
      model,
      ms,
      in: u.prompt_tokens != null ? u.prompt_tokens : u.input_tokens,
      out: u.completion_tokens != null ? u.completion_tokens : u.output_tokens,
      cache_hit: u.prompt_cache_hit_tokens,
      cache_miss: u.prompt_cache_miss_tokens,
      cache_read: u.cache_read_input_tokens,
      cache_write: u.cache_creation_input_tokens,
    }));
  } catch (_) { /* logging must never break a call */ }
}

// A text block marked { cache: true } ends the part of the prompt that stays the same between calls.
// Anthropic needs an explicit marker there; the other providers cache the start of the prompt by themselves.
function anthropicContent(content) {
  if (!Array.isArray(content)) return content;
  return content.map((b) => {
    if (b && b.cache) {
      const { cache, ...rest } = b;
      return { ...rest, cache_control: { type: 'ephemeral' } };
    }
    return b;
  });
}

function parseAnswer(raw, finish, model, alt) {
  try {
    return extractJson(raw);
  } catch (e) {
    if (alt) {
      try { return extractJson(String(alt)); } catch (_) { /* fall through */ }
    }
    const kind = raw.trim() ? 'prose' : 'empty';
    if (kind === 'prose') console.log(`${providerName()} (${model}) answered in prose, first 300 characters: ${raw.slice(0, 300)}`);
    const said = raw.trim() ? `: "${raw.trim().replace(/\s+/g, ' ').slice(0, 120)}"` : '';
    throw new ModelError(`${providerName()} (${model}) did not answer in JSON (finish: ${finish || '?'}, ${raw.length} chars)${said}`, kind, { finish, raw });
  }
}

// One model call that must answer with a single JSON object. Works with Anthropic or any
// OpenAI-style API (DeepSeek by default). Pick the models with PLAN_MODEL and STEP_MODEL.
async function claudeJsonOnce({ model, system, content, maxTokens, timeoutMs, nudge, repair, temperature, stream, via }) {
  // via: another OpenAI-style service for this one call (the quick model on Groq).
  const p = via ? 'openai-compatible' : provider();
  const sys = system + (nudge ? JSON_NUDGE : '');
  if (p === 'anthropic') {
    const body = {
      model,
      max_tokens: maxTokens || 800,
      system: [{ type: 'text', text: sys, cache_control: { type: 'ephemeral' } }],
      messages: [{ role: 'user', content: anthropicContent(content) }, ...repairTurns(repair)],
    };
    const hdr = {
      'x-api-key': process.env.ANTHROPIC_API_KEY || '',
      'anthropic-version': '2023-06-01',
      'content-type': 'application/json',
    };
    if (stream) {
      const s = await postStream('https://api.anthropic.com/v1/messages', hdr, body, timeoutMs, model, true);
      return parseAnswer(s.raw, s.finish, model);
    }
    const j = await post('https://api.anthropic.com/v1/messages', hdr, body, timeoutMs, model);
    const raw = (j.content || []).filter((b) => b.type === 'text').map((b) => b.text).join('');
    return parseAnswer(raw, j.stop_reason, model);
  }

  // OpenAI-style chat completions (DeepSeek and others). response_format json_object makes DeepSeek
  // answer with JSON; thinking stays off (see extraBody).
  const base = via ? via.base : (process.env.LLM_BASE_URL || (p === 'deepseek' ? 'https://api.deepseek.com' : 'https://api.openai.com')).replace(/\/+$/, '');
  const key = via ? via.key : process.env.LLM_API_KEY || (p === 'deepseek' ? process.env.DEEPSEEK_API_KEY : '') || '';
  const vision = !via && String(process.env.LLM_VISION || '').toLowerCase() === 'true';
  const blocks = Array.isArray(content) ? content : [{ type: 'text', text: String(content) }];
  const parts = [];
  for (const b of blocks) {
    if (b.type === 'text') parts.push({ type: 'text', text: b.text });
    else if (b.type === 'image' && vision) parts.push({ type: 'image_url', image_url: { url: 'data:image/jpeg;base64,' + b.source.data } });
  }
  const userContent = vision ? parts : parts.map((x) => x.text).join('\n');
  const oaBody = {
    model,
    max_tokens: maxTokens || 800,
    temperature: temperature || 0,
    response_format: { type: 'json_object' },
    ...(via ? via.extra || {} : extraBody()),
    messages: [
      { role: 'system', content: sys + '\nRespond with a single valid JSON object only.' },
      { role: 'user', content: userContent },
      ...repairTurns(repair),
    ],
  };
  const oaHdr = { authorization: 'Bearer ' + key, 'content-type': 'application/json' };
  if (stream) {
    const s = await postStream(base + '/chat/completions', oaHdr, oaBody, timeoutMs, model, false);
    return parseAnswer(s.raw, s.finish, model);
  }
  const j = await post(base + '/chat/completions', oaHdr, oaBody, timeoutMs, model);
  const ch = (j.choices || [])[0] || {};
  const msg = ch.message || {};
  return parseAnswer(String(msg.content || ''), ch.finish_reason, model, msg.reasoning_content);
}

// After an answer in words, the model is shown its own answer and asked to give the same thing as
// the JSON object the instructions ask for. Asking the same question again gets the same words back.
function repairTurns(raw) {
  if (!raw) return [];
  return [
    { role: 'assistant', content: String(raw).slice(0, 2000) },
    {
      role: 'user',
      content:
        'That was not JSON. Give your answer again as one JSON object in exactly the format the instructions ask for, ' +
        'with no words outside it. If you meant that the job is finished, cannot be done or needs the person, use that kind of action.',
    },
  ];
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

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// The model call every endpoint uses. It survives a dropped connection: a network error, a timeout,
// a busy (429) or failing (5xx) provider is tried again with a short pause, up to 3 tries. An answer
// in prose instead of JSON is tried once more with a "JSON only" nudge, and an empty or cut-off answer
// once more with much more room. Everything stays inside Vercel's 60 second limit.
async function claudeJson(opts) {
  const fromPlan = clientAnswer(opts);
  if (fromPlan !== undefined) return fromPlan;
  const base = opts.maxTokens || 800;
  const perCall = Math.max(5000, Number(opts.timeoutMs) || Number(process.env.LLM_TIMEOUT_MS) || 25000);
  const deadline = Date.now() + (Number(opts.budgetMs) || 52000);
  let tokens = base * 3;
  let nudge = false;
  let repair = null;
  let temperature = 0;
  let formatTries = 0;
  let netTries = 0;
  let lastErr;
  for (let attempt = 0; attempt < 5; attempt++) {
    const left = deadline - Date.now();
    if (attempt > 0 && left < 4000) break;
    try {
      return await claudeJsonOnce({ ...opts, maxTokens: tokens, nudge, repair, temperature, timeoutMs: Math.min(perCall, Math.max(3000, left)) });
    } catch (e) {
      lastErr = e;
      const kind = e && e.kind;
      if (kind === 'prose' || kind === 'empty') {
        // 1st: show the model its own words and ask for them as JSON. 2nd: start over with a
        // little randomness, since the same question at temperature 0 gets the same answer.
        formatTries += 1;
        if (formatTries > 2) break;
        nudge = true;
        if (kind === 'empty' || e.finish === 'length') tokens = base * 8;
        if (formatTries === 1 && kind === 'prose' && e.raw) {
          repair = e.raw;
        } else {
          repair = null;
          temperature = 0.6;
        }
        console.log(`model answered in words, trying again (${formatTries === 1 && repair ? 'asking for JSON' : 'fresh answer'})`);
        continue;
      }
      if (!['network', 'timeout', 'busy', 'server'].includes(kind)) throw e;
      netTries += 1;
      if (netTries >= 3) break;
      console.log(`model call failed (${e.message}), trying again (${netTries + 1} of 3)`);
      await sleep(kind === 'busy' ? 2500 * netTries : 800 * netTries);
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

// QUICK_PROVIDER=groq (optional): one simple move goes to QUICK_MODEL on Groq (GROQ_API_KEY, the key
// Whisper already uses). Groq's chat models read no pictures, so a step with a screenshot stays on the
// main provider, and so does any step where Groq fails or is slow.
function quickVia(model) {
  if (String(process.env.QUICK_PROVIDER || '').toLowerCase() !== 'groq' || !process.env.GROQ_API_KEY) return null;
  const extra = /gpt-oss/i.test(String(model || '')) ? { reasoning_effort: 'low' } : {};
  return { base: 'https://api.groq.com/openai/v1', key: process.env.GROQ_API_KEY, extra };
}

async function quickJson(opts) {
  if (clientLlm.getStore()) return claudeJson(opts);
  const blocks = Array.isArray(opts.content) ? opts.content : [];
  const picture = blocks.some((b) => b && b.type === 'image');
  const model = process.env.QUICK_MODEL;
  const via = !picture && model ? quickVia(model) : null;
  if (via) {
    try {
      const a = await claudeJsonOnce({ ...opts, model, via, maxTokens: (opts.maxTokens || 260) * 3, timeoutMs: 4000, temperature: 0 });
      a.__quick = 'groq';
      return a;
    } catch (e) {
      console.log('quick model on Groq failed, using the main model: ' + String((e && e.message) || e).slice(0, 200));
    }
  }
  // Without Groq (or when it failed): the main provider. pickModel('quick') is the step model when
  // QUICK_PROVIDER=groq, otherwise QUICK_MODEL of the main provider or the step model.
  const main = pickModel('quick');
  return claudeJson({ ...opts, model: main });
}

// One call on Groq (QUICK_PROVIDER=groq with GROQ_API_KEY), text only, or null when it isn't set up,
// fails or is slow; the caller then asks the main model as usual.
async function groqJson(opts, model) {
  if (clientLlm.getStore()) return null;
  if (!model || !quickVia(model)) return null;
  const blocks = Array.isArray(opts.content) ? opts.content : [];
  if (blocks.some((b) => b && b.type === 'image')) return null;
  try {
    return await claudeJsonOnce({ ...opts, model, via: quickVia(model), maxTokens: (opts.maxTokens || 900) * 2, timeoutMs: opts.timeoutMs || 5000, temperature: 0 });
  } catch (e) {
    console.log('Groq failed, using the main model: ' + String((e && e.message) || e).slice(0, 200));
    return null;
  }
}

module.exports = { allowed, readRaw, readJson, send, claudeJson, quickJson, groqJson, imageBlock, pickModel, noDash, visionOn };
