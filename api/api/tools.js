// One serverless function for several small routes, because Vercel's Hobby plan allows at most 12
// functions per deployment (adding api/decide.js and api/workflows.js as their own functions made the
// deployment fail). vercel.json sends /api/decide and /api/workflows here with ?route=...; the app's
// addresses stay the same. Add new small routes here, not as new files without the _ prefix.
// The website's routes live here too: /api/site-config, /api/download and /api/waitlist.
'use strict';

const routes = {
  decide: () => require('./_decide'),
  workflows: () => require('./_workflows_route'),
  live: () => require('./_live'),
  site: () => require('./_site'),
  download: () => require('./_download'),
  waitlist: () => require('./_waitlist'),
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
  if (!route) route = /decide/.test(req.url || '') ? 'decide' : /workflows/.test(req.url || '') ? 'workflows' : /live-voice/.test(req.url || '') ? 'live' : /site-config/.test(req.url || '') ? 'site' : /download/.test(req.url || '') ? 'download' : /waitlist/.test(req.url || '') ? 'waitlist' : '';
  const load = routes[route];
  if (!load) {
    res.statusCode = 404;
    res.setHeader('content-type', 'application/json');
    return res.end(JSON.stringify({ error: 'unknown route' }));
  }
  return load()(req, res);
};
