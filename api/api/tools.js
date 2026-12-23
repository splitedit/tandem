// One serverless function for several small routes, because Vercel's Hobby plan allows at most 12
// functions per deployment (adding api/decide.js and api/workflows.js as their own functions made the
// deployment fail). vercel.json sends /api/decide and /api/workflows here with ?route=...; the app's
// addresses stay the same. Add new small routes here, not as new files without the _ prefix.
// The website's routes live here too: /api/site-config, /api/download and /api/waitlist.
// /api/where tells installed apps the server's current address, so a domain change reaches them.
// /api/handoff, /api/session and /api/usage are the public app's accounts (see _auth.js).
'use strict';

const routes = {
  decide: () => require('./_decide'),
  workflows: () => require('./_workflows_route'),
  live: () => require('./_live'),
  site: () => require('./_site'),
  download: () => require('./_download'),
  waitlist: () => require('./_waitlist'),
  where: () => require('./_where'),
  handoff: () => require('./_handoff'),
  session: () => require('./_session'),
  usage: () => require('./_usage'),
  otp: () => require('./_otp'),
  // The Android app's streaming AI route (android/ in this repo).
  phone: () => require('./_phone'),
};

module.exports = async (req, res) => {
  let route = req.query && req.query.route;
  if (!route) {
    try {
      route = new URL(req.url, 'http://local').searchParams.get('route');
    } catch (e) {
      route = null;
    }
  }
  if (!route) route = /decide/.test(req.url || '') ? 'decide' : /workflows/.test(req.url || '') ? 'workflows' : /live-voice/.test(req.url || '') ? 'live' : /site-config/.test(req.url || '') ? 'site' : /download/.test(req.url || '') ? 'download' : /waitlist/.test(req.url || '') ? 'waitlist' : /\/api\/where/.test(req.url || '') ? 'where' : /\/api\/handoff/.test(req.url || '') ? 'handoff' : /\/api\/session/.test(req.url || '') ? 'session' : /\/api\/usage/.test(req.url || '') ? 'usage' : /\/api\/otp/.test(req.url || '') ? 'otp' : /\/api\/phone/.test(req.url || '') ? 'phone' : '';
  const load = routes[route];
  if (!load) {
    res.statusCode = 404;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: 'unknown route' }));
  }
  return load()(req, res);
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
