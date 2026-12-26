// POST {app, question, goal, window} -> {steps: [...], tips: [...], cached, found}
// A silent how-to lookup for an agent that does not know how to do something in an app, or is stuck.
// The answer is cached as a playbook (source "lookup"), so the next time it is instant (see _howto.js).
// Nothing is shown or said to the person: the steps only go into the agent's history.
'use strict';
const { allowed, readJson, send } = require('./_lib');
const { howTo } = require('./_howto');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  require('./_meter').flat('research');
  try {
    const b = await readJson(req);
    if (!String(b.question || '').trim()) return send(res, 400, { error: 'no question' });
    const h = await howTo(b);
    send(res, 200, { found: h.found, cached: h.cached, steps: h.steps, tips: h.tips, playbook_id: h.playbook_id || null });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
