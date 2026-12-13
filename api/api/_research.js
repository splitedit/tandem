// Web research for questions and "find me ..." requests: search the web, read the top pages,
// and answer from what they actually say. Much faster and more reliable than an agent scrolling
// through pages in the browser.
//   TAVILY_API_KEY   optional, best results (tavily.com)
//   BRAVE_API_KEY    optional (Brave Search API)
//   with neither, DuckDuckGo's plain HTML results are used.
'use strict';
const { claudeJson, noDash, pickModel } = require('./_lib');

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

async function search(q) {
  if (process.env.TAVILY_API_KEY) {
    const r = await timed('https://api.tavily.com/search', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ api_key: process.env.TAVILY_API_KEY, query: q, max_results: 6, include_answer: true }),
    }, 8000);
    const j = await r.json();
    return {
      answer: j.answer || '',
      results: (j.results || []).map((x) => ({ title: x.title, url: x.url, snippet: String(x.content || '').slice(0, 500) })),
    };
  }
  if (process.env.BRAVE_API_KEY) {
    const r = await timed('https://api.search.brave.com/res/v1/web/search?count=8&q=' + encodeURIComponent(q), {
      headers: { accept: 'application/json', 'x-subscription-token': process.env.BRAVE_API_KEY },
    }, 8000);
    const j = await r.json();
    return {
      answer: '',
      results: (((j.web || {}).results) || []).map((x) => ({ title: decode(x.title), url: x.url, snippet: decode(x.description) })),
    };
  }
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

// The readable text of a page, plus its download-looking links (for "find the download link").
async function readPage(url) {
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
    ).slice(0, 5000);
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

module.exports = { research, search };
