// Public settings for the website (route=site, served at /api/site-config).
// Every Vercel environment variable that starts with SITE_ is sent to the website without the
// prefix: SITE_CONTACT_EMAIL fills every [CONTACT EMAIL] on the pages. Nothing else is sent,
// except the two Supabase values the sign-up page needs (the anon key is public by design).
'use strict';

module.exports = async (req, res) => {
  const out = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (k.startsWith('SITE_') && v) out[k.slice(5)] = v;
  }
  if (process.env.SUPABASE_URL) out.SUPABASE_URL = process.env.SUPABASE_URL;
  if (process.env.SUPABASE_ANON_KEY) out.SUPABASE_ANON_KEY = process.env.SUPABASE_ANON_KEY;
  res.statusCode = 200;
  res.setHeader('content-type', 'application/json; charset=utf-8');
  res.setHeader('cache-control', 'public, max-age=60, s-maxage=300');
  res.end(JSON.stringify(out));
};
