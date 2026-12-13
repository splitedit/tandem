// POST {agent, window, goal, ok, outcome, steps[]} -> {ok, stored}
// The app sends this after each agent finishes. Saved to Supabase when it is set up.
'use strict';
const { allowed, readJson, send } = require('./_lib');
const { enabled, saveRun } = require('./_memory');

module.exports = async (req, res) => {
  if (!allowed(req, res)) return;
  try {
    if (!enabled()) return send(res, 200, { ok: true, stored: false });
    const stored = await saveRun(await readJson(req));
    send(res, 200, { ok: true, stored });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
