// POST {topic, mode, sources: [{url, title, notes: [...]}]} -> {title, text}
// Writes the research summary from the notes the research agent took. The text is plain (no markdown
// symbols), laid out for Notepad: a title, short paragraphs and the list of sources at the end.
'use strict';
const { allowed, readJson, send } = require('./_lib');
const { writeSummary, serverResearch } = require('./_write');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    const b = await readJson(req);
    // {op: "research", topic, mode}: the server searches, reads and writes it in one go.
    if (b.op === 'research') {
      require('./_meter').flat('research', 3);
      return send(res, 200, await serverResearch(b.topic, b.mode));
    }
    send(res, 200, await writeSummary(b.topic, b.mode, b.sources));
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
