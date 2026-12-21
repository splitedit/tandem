// Working time (route=usage, served at /api/usage): POST { seconds } from a signed-in app adds
// that much of Remy working to today (at most 2 minutes per report) and returns
// { plan, used, limit }. { seconds: 0 } only reads it. Works past the limit too, so the app can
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
    if (secs > 0) await auth.addUsage(req.tandem.user, secs);
    const s = await auth.standing(req.tandem.user, true);
    return send(res, 200, { plan: s.plan, used: s.used, limit: s.limit });
  } catch (e) {
    return send(res, 502, { error: 'Usage could not be saved.' });
  }
};
