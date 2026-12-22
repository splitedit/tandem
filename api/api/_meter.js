// What each request from the public app costs, in US dollars, so the free plan is a daily budget of
// real cost instead of a number of minutes. Every AI call (tokens in and out, at the model's price),
// spoken reply (characters), transcription and web lookup adds to the request's total; when the
// response is sent, the total is added to the person's day (_auth.addCost).
//
// Prices are list prices per million tokens and can be changed without code in Vercel:
//   TANDEM_PRICES  JSON, e.g. {"deepseek":{"in":0.44,"hit":0.006,"out":1.32}}  (matched by model name)
//   TANDEM_COSTS   JSON, e.g. {"speak_per_1k_chars":0.015,"transcribe":0.0005,"research":0.004}
// They err on the high side (peak prices, no cache when it can't be seen), so the budget runs out a
// little early rather than late.
//
// What a person is charged is the provider cost times TANDEM_COST_MARKUP (default 5): the plan's
// budget is in those marked-up dollars, so the difference is Tandem's margin.
'use strict';

const { AsyncLocalStorage } = require('async_hooks');

const store = new AsyncLocalStorage();

const DEFAULT_PRICES = {
  // matched in this order against the model name (lower case)
  'deepseek': { in: 0.44, hit: 0.006, out: 1.32 },
  'claude-haiku': { in: 1, hit: 0.1, out: 5 },
  'claude-sonnet': { in: 3, hit: 0.3, out: 15 },
  'claude-opus': { in: 5, hit: 0.5, out: 25 },
  'llama': { in: 0.1, hit: 0.1, out: 0.3 },
  'gpt-oss': { in: 0.15, hit: 0.15, out: 0.6 },
  '*': { in: 1, hit: 0.1, out: 4 },
};
const DEFAULT_COSTS = { speak_per_1k_chars: 0.015, transcribe: 0.0005, research: 0.004 };

function json(name, fallback) {
  try {
    const v = JSON.parse(process.env[name] || '');
    return v && typeof v === 'object' ? { ...fallback, ...v } : fallback;
  } catch (e) {
    return fallback;
  }
}

function price(model) {
  const p = json('TANDEM_PRICES', DEFAULT_PRICES);
  const m = String(model || '').toLowerCase();
  const key = Object.keys(p).find((k) => k !== '*' && m.includes(k));
  return p[key || '*'] || DEFAULT_PRICES['*'];
}

/** Wraps a route so everything it does is counted against one total (module.exports = wrap(...)). */
function wrap(fn) {
  const w = (req, res) => store.run({ cost: 0, calls: 0 }, () => fn(req, res));
  // Keeps settings a route exports with itself (such as config: { api: { bodyParser: false } }).
  return Object.assign(w, fn);
}

/** The running total for this request (started by wrap). */
function start() {
  let s = store.getStore();
  if (!s) {
    s = { cost: 0, calls: 0 };
    store.enterWith(s);
  }
  return s;
}

function markup() {
  const n = Number(process.env.TANDEM_COST_MARKUP || 5);
  return Number.isFinite(n) && n >= 1 ? n : 5;
}

function add(usd) {
  const s = store.getStore();
  if (!s || !(usd > 0)) return;
  s.raw = (s.raw || 0) + usd;
  s.cost += usd * markup();
  s.calls += 1;
}

/** An AI call with the token counts the provider reported. */
function tokens(model, input, output, cacheHit) {
  const p = price(model);
  const hit = Math.max(0, Number(cacheHit) || 0);
  const miss = Math.max(0, (Number(input) || 0) - hit);
  add((miss * p.in + hit * p.hit + (Number(output) || 0) * p.out) / 1e6);
}

/** A streamed AI call cut off early (no counts reported): estimated from the text, about 4 characters a token. */
function estimate(model, inputChars, outputChars, images) {
  tokens(model, Math.ceil((inputChars || 0) / 4) + (images || 0) * 1500, Math.ceil((outputChars || 0) / 4), 0);
}

function flat(name, units) {
  const c = json('TANDEM_COSTS', DEFAULT_COSTS);
  const v = Number(c[name]) || 0;
  add(v * (units == null ? 1 : units));
}

module.exports = { wrap, start, add, tokens, estimate, flat, price, markup };
