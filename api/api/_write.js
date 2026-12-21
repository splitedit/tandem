// Writes a research summary from notes taken on web pages (shared by synthesize.js, after the browser
// research agent, and plan.js, when the server does the research itself).
'use strict';
const { claudeJson, pickModel, noDash } = require('./_lib');
const { cleanUrl, isSearchPage } = require('./_research');

const LENGTH = { quick: '200 to 300 words', standard: '400 to 650 words', deep: '800 to 1300 words' };

const SYSTEM = `You write a research summary for a person from notes taken on web pages. Answer with ONLY this JSON:
{"title": "a clear title for the summary",
 "text": "the whole summary as plain text"}

How to write "text":
- Start with the title on the first line, then a blank line.
- Then a short opening paragraph that answers the main question directly.
- Then a few short sections. Each section starts with a plain heading on its own line (no #, no stars,
  no markdown), followed by one or two paragraphs. Use full sentences with proper punctuation.
- Where sources disagree, say so.
- End with a line "Sources:" followed by the sources you used as a numbered list, one per line,
  "1. Title, https://...". Use only the URLs you were given.
- Only use facts in the notes. Never invent a fact, a number or a source.
- Money and size figures (market size, revenue, sales): give each with its unit and currency, its year and
  its scope (country or region, product or segment, actual or forecast), and name the source by its number,
  for example "about 21 billion US dollars in the US in 2024 [2]". Never give a bare figure.
- If sources give figures for the same thing that differ by more than two times, do not pick one or average
  them: give both with their sources and say plainly that the sources disagree, and why if the notes show it
  (a different year, region or definition). If a figure looks out of line with the others, say that the
  source states it rather than presenting it as settled.
- Prices of a product from shops: give the price of one unit of that exact product (model and size) from
  each shop, with the seller and the link. If a page shows a bundle, several items or a different model,
  say so beside the price and do not present it as the product's price.
- Leave out anything that reads like chart axis or legend text (such as "a data range of 0.45 to 0.58"),
  page navigation or cookie notices. They are not findings.
- Never use em dashes or en dashes. Use a comma, a full stop, a colon or brackets instead.`;


// sources: [{url, title, notes: [...]}] -> {title, text, empty?}
async function writeSummary(topicIn, modeIn, sourcesIn) {
  const mode = ['quick', 'standard', 'deep'].includes(modeIn) ? modeIn : 'standard';
  const topic = String(topicIn || '').replace(/^\s*research:\s*/i, '').slice(0, 600);
  const sources = (Array.isArray(sourcesIn) ? sourcesIn : [])
    .slice(0, 25)
    .filter((s) => s && Array.isArray(s.notes) && s.notes.length && !isSearchPage(s.url))
    .map((s) => ({ ...s, url: cleanUrl(s.url) }));
  if (!sources.length) return { title: topic, text: '', empty: true };
  const text =
    'Topic: ' + topic +
    '\nLength: about ' + LENGTH[mode] +
    '\n\nNotes by source:\n' +
    sources.map((s, i) => `[${i + 1}] ${String(s.title || '').slice(0, 160)} ${String(s.url || '').slice(0, 400)}\n` + s.notes.slice(0, 8).map((n) => '- ' + String(n).slice(0, 300)).join('\n')).join('\n\n');
  const maxTokens = mode === 'deep' ? 1400 : mode === 'quick' ? 500 : 900;
  // A long summary takes a while to write, so this call may wait longer than a step before it is retried.
  const a = await claudeJson({ model: process.env.RESEARCH_MODEL || pickModel('plan'), system: SYSTEM, content: [{ type: 'text', text }], maxTokens, timeoutMs: 45000, budgetMs: 55000 });
  const out = noDash(String(a.text || '')).replace(/\r?\n/g, '\r\n').trim();
  return { title: noDash(String(a.title || topic)).slice(0, 200), text: out };
}

// The research done on the server instead of in the browser: one web search, the top pages read side by
// side, the parts about the topic kept as notes, and the summary written from them. Seconds instead of a
// minute of an agent clicking through pages. Used unless the person asked to watch it in the browser.
async function serverResearch(topicIn, modeIn) {
  const { search, readPage, focusText } = require('./_research');
  const mode = ['quick', 'standard', 'deep'].includes(modeIn) ? modeIn : 'standard';
  const topic = String(topicIn || '').replace(/^\s*research:\s*/i, '').slice(0, 300);
  const s = await search(topic);
  const want = mode === 'quick' ? 3 : mode === 'deep' ? 8 : 5;
  const picks = s.results.filter((r) => !isSearchPage(r.url)).slice(0, want);
  const pages = await Promise.all(
    picks.map((r) =>
      Promise.race([readPage(r.url, null, 40000).catch(() => null), new Promise((ok) => setTimeout(() => ok(null), 12000))])
    )
  );
  const sources = [];
  picks.forEach((r, i) => {
    const p = pages[i];
    const body = p && p.text ? focusText(p.text, topic, 2400) : r.snippet;
    if (!body) return;
    const notes = [];
    for (let k = 0; k < body.length && notes.length < 8; k += 300) notes.push(body.slice(k, k + 300));
    sources.push({ url: r.url, title: r.title, notes });
  });
  if (s.answer) sources.unshift({ url: picks[0] ? picks[0].url : '', title: 'Search summary', notes: [String(s.answer).slice(0, 300)] });
  const out = await writeSummary(topic, mode, sources.filter((x) => x.url));
  return { ...out, sources: sources.length };
}

module.exports = { writeSummary, serverResearch, LENGTH };
