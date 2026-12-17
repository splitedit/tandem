// POST {topic, mode, sources: [{url, title, notes: [...]}]} -> {title, text}
// Writes the research summary from the notes the research agent took. The text is plain (no markdown
// symbols), laid out for Notepad: a title, short paragraphs and the list of sources at the end.
'use strict';
const { allowed, readJson, send, claudeJson, pickModel, noDash } = require('./_lib');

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
- Never use em dashes or en dashes. Use a comma, a full stop, a colon or brackets instead.`;

module.exports = async (req, res) => {
  if (!allowed(req, res)) return;
  try {
    const b = await readJson(req);
    const mode = ['quick', 'standard', 'deep'].includes(b.mode) ? b.mode : 'standard';
    const topic = String(b.topic || '').replace(/^\s*research:\s*/i, '').slice(0, 600);
    const sources = (Array.isArray(b.sources) ? b.sources : []).slice(0, 25).filter((s) => s && Array.isArray(s.notes) && s.notes.length);
    if (!sources.length) return send(res, 200, { title: topic, text: '', empty: true });
    const text =
      'Topic: ' + topic +
      '\nLength: about ' + LENGTH[mode] +
      '\n\nNotes by source:\n' +
      sources.map((s, i) => `[${i + 1}] ${String(s.title || '').slice(0, 160)} ${String(s.url || '').slice(0, 400)}\n` + s.notes.slice(0, 8).map((n) => '- ' + String(n).slice(0, 300)).join('\n')).join('\n\n');
    const maxTokens = mode === 'deep' ? 1400 : mode === 'quick' ? 500 : 900;
    const a = await claudeJson({ model: process.env.RESEARCH_MODEL || pickModel('plan'), system: SYSTEM, content: [{ type: 'text', text }], maxTokens });
    const out = noDash(String(a.text || '')).replace(/\r?\n/g, '\r\n').trim();
    send(res, 200, { title: noDash(String(a.title || topic)).slice(0, 200), text: out });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
