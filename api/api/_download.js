// The website's download button (route=download, served at /api/download).
// Always serves the newest Windows installer that GitHub Actions published: it lists the
// repo's releases (newest first, pre-releases included because every build is one) and takes
// the first one with a setup .exe. The repo is private, so it needs GITHUB_RELEASES_TOKEN
// (read-only access to this repo's contents) set on Vercel.
//   /api/download          -> redirects to a short-lived link to the newest tandem setup .exe
//   /api/download?info=1   -> { ok, name, size, version, published } for the page
//   /api/download?url=1    -> the same plus { url } so the page can show live progress
// DOWNLOAD_URL, if set, overrides all of this with a fixed link.
'use strict';

const REPO = process.env.GITHUB_RELEASES_REPO || 'splitedit/tandem';
let cache = { at: 0, rel: null };

function send(res, code, body, extra) {
  res.statusCode = code;
  res.setHeader('content-type', 'application/json; charset=utf-8');
  res.setHeader('cache-control', 'no-store');
  for (const [k, v] of Object.entries(extra || {})) res.setHeader(k, v);
  res.end(JSON.stringify(body));
}

async function newest(token) {
  if (cache.rel && Date.now() - cache.at < 60 * 1000) return cache.rel;
  const r = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=20`, {
    headers: { authorization: `Bearer ${token}`, accept: 'application/vnd.github+json', 'user-agent': 'tandem-site' },
  });
  if (!r.ok) throw new Error(`GitHub said ${r.status}`);
  const list = await r.json();
  for (const rel of list) {
    if (rel.draft) continue;
    const exe = (rel.assets || []).find((a) => /setup\.exe$/i.test(a.name)) || (rel.assets || []).find((a) => /\.exe$/i.test(a.name));
    if (exe) {
      cache = { at: Date.now(), rel: { asset: exe, version: rel.name || rel.tag_name, tag: rel.tag_name, published: rel.published_at } };
      return cache.rel;
    }
  }
  throw new Error('No release has a Windows installer yet.');
}

async function signed(token, asset) {
  // GitHub answers the asset API with a redirect to a link that works without a token for a few minutes.
  const r = await fetch(`https://api.github.com/repos/${REPO}/releases/assets/${asset.id}`, {
    headers: { authorization: `Bearer ${token}`, accept: 'application/octet-stream', 'user-agent': 'tandem-site' },
    redirect: 'manual',
  });
  const loc = r.headers.get('location');
  if (!loc) throw new Error(`GitHub said ${r.status} for the installer`);
  return loc;
}

module.exports = async (req, res) => {
  const q = new URL(req.url, 'http://local').searchParams;
  const fixed = process.env.DOWNLOAD_URL;
  if (fixed) {
    if (q.has('info') || q.has('url')) return send(res, 200, { ok: true, name: process.env.DOWNLOAD_NAME || 'tandem-setup.exe', size: Number(process.env.DOWNLOAD_SIZE || 0), version: process.env.DOWNLOAD_VERSION || '', url: fixed });
    res.statusCode = 302; res.setHeader('location', fixed); res.setHeader('cache-control', 'no-store'); return res.end();
  }
  const token = process.env.GITHUB_RELEASES_TOKEN || process.env.GITHUB_TOKEN;
  if (!token) return send(res, 503, { ok: false, error: 'The download isn\u2019t ready yet. Check back soon.', detail: 'Set GITHUB_RELEASES_TOKEN on Vercel.' });
  try {
    const rel = await newest(token);
    const meta = { ok: true, name: rel.asset.name, size: rel.asset.size, version: rel.version, tag: rel.tag, published: rel.published };
    if (q.has('info')) return send(res, 200, meta, { 'cache-control': 'public, max-age=60' });
    const url = await signed(token, rel.asset);
    if (q.has('url')) return send(res, 200, Object.assign(meta, { url }));
    res.statusCode = 302;
    res.setHeader('location', url);
    res.setHeader('cache-control', 'no-store');
    return res.end();
  } catch (e) {
    return send(res, 502, { ok: false, error: 'The download could not start. Try again in a minute.', detail: String(e.message || e) });
  }
};
