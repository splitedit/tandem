// Today's use (route=usage, served at /api/usage): returns { plan, used, limit } in millionths of
// a dollar of cost (see _meter.js). Older apps still send { seconds }; time no longer counts. Works past the limit too, so the app can
// show where you stand.
'use strict';

const { allowed, readJson, send } = require('./_lib');
const auth = require('./_auth');

module.exports = async (req, res) => {
  if (!(await allowed(req, res, { skipLimit: true }))) return;
  if (!req.tandem || !req.tandem.user) return send(res, 200, { plan: 'admin', used: 0, limit: 0 });
  let b = {};
  try { b = await readJson(req); } catch (e) {}
  const secs = Math.max(0, Math.min(120, Number(b && b.seconds) || 0));
  try {
    // Time no longer counts (use is the cost of what Remy does, added per request); this only reads.
    void secs;
    const s = await auth.standing(req.tandem.user, true);
    return send(res, 200, { plan: s.plan, used: s.used, limit: s.limit });
  } catch (e) {
    return send(res, 502, { error: 'Usage could not be saved.' });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
