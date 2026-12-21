// Where the server is now (route=where, served at /api/where). Installed apps ask this at start,
// so when the website moves to a new domain they follow it without an update or a settings file.
// The answer is Vercel's production domain (set automatically when you change domains), or
// TANDEM_PUBLIC_URL if you set one.
'use strict';

module.exports = async (req, res) => {
  const set = String(process.env.TANDEM_PUBLIC_URL || '').trim().replace(/\/+$/, '');
  const prod = String(process.env.VERCEL_PROJECT_PRODUCTION_URL || '').trim();
  const base = set || (prod ? `https://${prod}` : `https://${req.headers.host || ''}`);
  res.statusCode = 200;
  res.setHeader('content-type', 'application/json; charset=utf-8');
  res.setHeader('cache-control', 'public, max-age=60, s-maxage=300');
  res.end(JSON.stringify({ base }));
};
