// Web research for questions and "find me ..." requests: search the web, read the top pages,
// and answer from what they actually say. Much faster and more reliable than an agent scrolling
// through pages in the browser.
//   TAVILY_API_KEY     first choice (tavily.com)
//   FIRECRAWL_API_KEY  backup when Tavily fails or its credits run out; also reads pages that block a plain fetch
//   BRAVE_API_KEY      optional third choice (Brave Search API)
//   with none of them working, DuckDuckGo's plain HTML results are used.
'use strict';
const { claudeJson, noDash, pickModel } = require('./_lib');
const { cached } = require('./_cache');

const UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36';

async function timed(url, opts, ms) {
  const ctl = new AbortController();
  const t = setTimeout(() => ctl.abort(), ms);
  try {
    return await fetch(url, { ...opts, signal: ctl.signal });
  } finally {
    clearTimeout(t);
  }
}

const decode = (s) =>
  String(s || '')
    .replace(/<[^>]+>/g, '')
    .replace(/&amp;/g, '&')
    .replace(/&quot;/g, '"')
    .replace(/&#x27;|&#39;/g, "'")
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&nbsp;/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();

const rows = (list) =>
  (list || [])
    .filter((x) => x && /^https?:\/\//.test(x.url || ''))
    .map((x) => ({ title: decode(x.title), url: x.url, snippet: decode(x.content || x.description || x.snippet || '').slice(0, 500) }));

async function tavily(q) {
  const r = await timed('https://api.tavily.com/search', {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: 'Bearer ' + process.env.TAVILY_API_KEY },
    body: JSON.stringify({ query: q, max_results: 6, include_answer: true }),
  }, 8000);
  if (!r.ok) throw new Error('Tavily search error ' + r.status); // 401/429/432/433 = bad key, rate limit or credits used up
  const j = await r.json();
  const results = rows(j.results);
  if (!results.length) throw new Error('tavily empty');
  return { answer: j.answer || '', results };
}

async function firecrawlSearch(q) {
  const r = await timed('https://api.firecrawl.dev/v2/search', {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: 'Bearer ' + process.env.FIRECRAWL_API_KEY },
    body: JSON.stringify({ query: q, limit: 6 }),
  }, 10000);
  if (!r.ok) throw new Error('Firecrawl search error ' + r.status);
  const j = await r.json();
  const d = j.data || {};
  const results = rows(Array.isArray(d) ? d : d.web);
  if (!results.length) throw new Error('firecrawl empty');
  return { answer: '', results };
}

async function brave(q) {
  const r = await timed('https://api.search.brave.com/res/v1/web/search?count=8&q=' + encodeURIComponent(q), {
    headers: { accept: 'application/json', 'x-subscription-token': process.env.BRAVE_API_KEY },
  }, 8000);
  if (!r.ok) throw new Error('Brave search error ' + r.status);
  const j = await r.json();
  const results = rows(((j.web || {}).results) || []);
  if (!results.length) throw new Error('brave empty');
  return { answer: '', results };
}

async function duckduckgo(q) {
  const r = await timed('https://html.duckduckgo.com/html/?q=' + encodeURIComponent(q), { headers: { 'user-agent': UA } }, 8000);
  const html = await r.text();
  const results = [];
  const re = /<a[^>]+class="result__a"[^>]+href="([^"]+)"[^>]*>([\s\S]*?)<\/a>[\s\S]*?(?:class="result__snippet"[^>]*>([\s\S]*?)<\/a>)?/g;
  let m;
  while ((m = re.exec(html)) && results.length < 8) {
    let url = m[1].replace(/&amp;/g, '&');
    const u = url.match(/[?&]uddg=([^&]+)/);
    if (u) url = decodeURIComponent(u[1]);
    if (url.startsWith('//')) url = 'https:' + url;
    if (!/^https?:\/\//.test(url) || /duckduckgo\.com\/y\.js/.test(url)) continue;
    results.push({ title: decode(m[2]), url, snippet: decode(m[3]) });
  }
  return { answer: '', results };
}

// Try each search service in order; the next one takes over when one errors, times out,
// returns nothing, or is out of credits.
async function searchLive(q) {
  const chain = [];
  if (process.env.TAVILY_API_KEY) chain.push(['tavily', tavily]);
  if (process.env.FIRECRAWL_API_KEY) chain.push(['firecrawl', firecrawlSearch]);
  if (process.env.BRAVE_API_KEY) chain.push(['brave', brave]);
  chain.push(['duckduckgo', duckduckgo]);
  let last = null;
  for (const [name, fn] of chain) {
    try {
      const out = await fn(q);
      if (out.results.length) {
        out.via = name;
        return out;
      }
    } catch (e) {
      last = e;
      console.error('search via ' + name + ' failed: ' + (e && e.message));
    }
  }
  return { answer: '', results: [], via: 'none', error: last && last.message };
}

// Firecrawl reads pages that block a plain fetch or are built by scripts.
async function firecrawlRead(url, max = 5000) {
  if (!process.env.FIRECRAWL_API_KEY) return null;
  try {
    const r = await timed('https://api.firecrawl.dev/v2/scrape', {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + process.env.FIRECRAWL_API_KEY },
      body: JSON.stringify({ url, formats: ['markdown', 'links'], onlyMainContent: true }),
    }, 12000);
    if (!r.ok) {
      console.log('Firecrawl could not read ' + url + ': error ' + r.status);
      return null;
    }
    const d = ((await r.json()) || {}).data || {};
    const text = String(d.markdown || '').replace(/\s+/g, ' ').slice(0, max);
    const links = [];
    for (const l of d.links || []) {
      const href = typeof l === 'string' ? l : l && l.url;
      if (href && /^https?:\/\//.test(href) && /download|\.exe|\.msi|\.dmg|\.zip|\.apk/i.test(href) && links.length < 25) {
        links.push({ text: '', url: href });
      }
    }
    return text ? { url, text, links } : null;
  } catch (e) {
    console.log('Firecrawl could not read ' + url + ': ' + (e && e.name === 'AbortError' ? 'no answer within 12 s' : (e && e.message) || e));
    return null;
  }
}

// prefer: 'firecrawl' reads with Firecrawl first (for the research agent, which reads pages a person
// chose to open); the default tries a quick plain fetch first.
async function readPageLive(url, prefer, max = 5000) {
  if (prefer === 'firecrawl') {
    const fc = await firecrawlRead(url, max);
    if (fc && fc.text.length > 200) return fc;
    return (await readPlain(url, max)) || fc;
  }
  const plain = await readPlain(url);
  // Pages that block a plain fetch, or that are built by scripts, come back thin: use Firecrawl for those.
  if (plain && plain.text.length > 400) return plain;
  return (await firecrawlRead(url)) || plain;
}

// The readable text of a page, plus its download-looking links (for "find the download link").
async function readPlain(url, max = 5000) {
  try {
    const r = await timed(url, { headers: { 'user-agent': UA, accept: 'text/html' }, redirect: 'follow' }, 3500);
    const ct = r.headers.get('content-type') || '';
    if (!r.ok || !ct.includes('html')) return null;
    const html = (await r.text()).slice(0, 600000);
    const links = [];
    const lre = /<a[^>]+href="([^"#]+)"[^>]*>([\s\S]*?)<\/a>/gi;
    let m;
    while ((m = lre.exec(html)) && links.length < 25) {
      const text = decode(m[2]);
      const href = m[1];
      if (/download|\.exe|\.msi|\.dmg|\.zip|\.apk/i.test(href + ' ' + text)) {
        try {
          links.push({ text: text.slice(0, 80), url: new URL(href, r.url || url).href });
        } catch (_) { /* bad link */ }
      }
    }
    const text = decode(
      html
        .replace(/<script[\s\S]*?<\/script>/gi, ' ')
        .replace(/<style[\s\S]*?<\/style>/gi, ' ')
        .replace(/<nav[\s\S]*?<\/nav>/gi, ' ')
        .replace(/<footer[\s\S]*?<\/footer>/gi, ' ')
    ).slice(0, max);
    return { url: r.url || url, text, links };
  } catch (e) {
    return null;
  }
}

const SYSTEM = `You answer a person's request using web search results and page text that you are given.
Answer with ONLY this JSON:
{"say": "the answer in one or two short spoken-style sentences, with the actual fact (a date, a number, a name)",
 "open": "the single best https URL to open for the person, or null",
 "found": true or false}

Rules:
- Only state facts that appear in the sources below. Never guess, never invent a date or a link.
- If the sources do not contain the answer, set "found": false and say plainly that you could not confirm it,
  and put the most useful source page in "open".
- For a download request, "open" must be the official download page or a direct download link that appears
  in the sources (prefer the official site, app stores or the maker's page). Never point to pirated copies of
  films, music, games or paid software; for a film or show, open where it is officially available instead and say so.
- For a plain question, "open" can be null, or the best source if the person asked to see it.
- Say what you found, not what you did. Do not say "I searched".
Write like a careful person. Never use em dashes or en dashes.`;

async function research(question, previous) {
  const s = await search(question);
  const top = s.results.slice(0, 3);
  const pages = (await Promise.all(top.slice(0, 2).map((r) => readPage(r.url)))).filter(Boolean);
  const text =
    (previous && previous.length ? 'Conversation so far:\n' + previous.slice(-6).join('\n') + '\n\n' : '') +
    'Request: ' + question +
    (s.answer ? '\n\nSearch summary: ' + s.answer : '') +
    '\n\nSearch results:\n' + s.results.map((r, i) => `[${i + 1}] ${r.title}\n${r.url}\n${r.snippet}`).join('\n\n') +
    '\n\nPage text:\n' +
    pages.map((p) => `From ${p.url}:\n${p.text}` + (p.links.length ? '\nDownload links on that page:\n' + p.links.map((l) => `- ${l.text}: ${l.url}`).join('\n') : '')).join('\n\n');
  const a = await claudeJson({ model: process.env.RESEARCH_MODEL || pickModel('plan'), system: SYSTEM, content: [{ type: 'text', text }], maxTokens: 300 });
  let open = typeof a.open === 'string' && /^https?:\/\//.test(a.open.trim()) ? a.open.trim() : null;
  // Only open links that really came from the search results or the pages.
  const known = new Set([...s.results.map((r) => r.url), ...pages.map((p) => p.url), ...pages.flatMap((p) => p.links.map((l) => l.url))]);
  if (open && !known.has(open)) open = top[0] ? top[0].url : null;
  return { say: noDash(a.say || ''), open, found: a.found === true };
}

// Tracking parameters that only say where a click came from. They are taken off source links, so the
// same page is seen as the same source and the links in a summary stay clean.
const TRACKING = /^(utm_.*|srsltid|gs_lcrp|gs_lp|gs_ssp|oq|aqs|sourceid|ie|ved|ei|sei|sca_esv|sca_upv|fbclid|gclid|gclsrc|dclid|gbraid|wbraid|msclkid|yclid|mc_cid|mc_eid|_hsenc|_hsmi|mkt_tok|igshid|si|ref_src|ref_url|spm|cmpid|rlz|uact|iflsig)$/i;

function cleanUrl(u) {
  try {
    const x = new URL(String(u || '').trim());
    for (const k of [...x.searchParams.keys()]) if (TRACKING.test(k)) x.searchParams.delete(k);
    // A text fragment (#:~:text=...) only highlights words on the page.
    if (/^#:~:/.test(x.hash)) x.hash = '';
    return x.href;
  } catch (e) {
    return String(u || '');
  }
}

// A search engine's results page is a list of links, never a source in its own right.
function isSearchPage(u) {
  try {
    const x = new URL(String(u || '').trim());
    const h = x.hostname.toLowerCase().replace(/^www\./, '');
    const p = x.pathname.toLowerCase();
    if (/(^|\.)google\.[a-z.]+$/.test(h) && (p === '/search' || p === '/url' || p === '/webhp' || (p === '/' && x.searchParams.has('q')))) return true;
    if (h === 'bing.com' && (p === '/search' || p.startsWith('/news/search'))) return true;
    if (/(^|\.)duckduckgo\.com$/.test(h) && (x.searchParams.has('q') || p.startsWith('/html'))) return true;
    if (/(^|\.)search\.yahoo\.com$/.test(h) || (h === 'search.brave.com') || (h === 'ecosia.org' && p === '/search')) return true;
    if (h === 'yandex.com' && p.startsWith('/search')) return true;
    if (h === 'baidu.com' && p === '/s') return true;
    return false;
  } catch (e) {
    return false;
  }
}

// Searches and page reads repeat (the same question twice, the same source for two questions), so both
// go through the shared cache. Searches are kept 30 minutes, pages 6 hours. Pages with a login or token
// in the address are never saved. TANDEM_NO_CACHE=1 turns the cache off.
async function search(q) {
  const norm = String(q || '').toLowerCase().replace(/\s+/g, ' ').trim();
  if (!norm) return searchLive(q);
  return cached('search', norm, 30 * 60, () => searchLive(q), (r) => r && Array.isArray(r.results) && r.results.length > 0 && r.via !== 'none');
}

async function readPage(url, prefer, max = 5000) {
  const u = String(url || '');
  if (!u || /\/\/[^/]*@|[?&](token|key|sig|signature|auth|session|password|pwd|code)=/i.test(u)) return readPageLive(url, prefer, max);
  return cached('page', { u: cleanUrl(u), prefer: prefer || '', max }, 6 * 3600, () => readPageLive(url, prefer, max), (r) => r && typeof r.text === 'string' && r.text.length > 200);
}

// The parts of a long page that are about the topic: the lines with the most topic words, kept in page
// order, up to `max` characters (the start of the page is always kept, it usually says what the page is).
const STOP = new Set('the and for with that this from what which when where who how are was were have has had into about your their them they its also than then there these those will would should could does did not but all any can our out more most some such only very just over under after before between three'.split(' '));
function focusText(text, topic, max = 9000) {
  const t = String(text || '');
  if (t.length <= max) return t;
  const keys = [...new Set(String(topic || '').toLowerCase().match(/[a-z0-9]{4,}/g) || [])].filter((w) => !STOP.has(w));
  const lines = t.split(/\n+/).map((l) => l.trim()).filter(Boolean);
  if (!keys.length) return t.slice(0, max);
  const head = t.slice(0, Math.min(1500, Math.floor(max / 5)));
  const scored = lines.map((l, i) => {
    const low = l.toLowerCase();
    let s = 0;
    for (const k of keys) if (low.includes(k)) s += 1;
    // Lines with figures next to topic words are usually the answer (population, price, date).
    if (s && /\d/.test(l)) s += 0.5;
    return { i, l, s };
  });
  const picked = new Set();
  let size = head.length;
  for (const x of scored.filter((x) => x.s > 0).sort((a, b) => b.s - a.s || a.i - b.i)) {
    if (size + x.l.length + 1 > max) continue;
    picked.add(x.i);
    // The line after a hit often holds its value (tables come out as one cell per line).
    if (lines[x.i + 1] && size + x.l.length + lines[x.i + 1].length + 2 <= max) picked.add(x.i + 1);
    size += x.l.length + 1;
  }
  return head + '\n...\n' + scored.filter((x) => picked.has(x.i)).map((x) => x.l).join('\n');
}

module.exports = { research, search, readPage, readPlain, firecrawlRead, cleanUrl, isSearchPage, focusText };
