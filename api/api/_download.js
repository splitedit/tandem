// The website's download buttons (route=download, served at /api/download).
// Always serves the newest installer GitHub Actions published for the system asked for: it lists the
// repo's releases (newest first, pre-releases included because every build is one) and takes the
// first one with the right file. The Windows workflow publishes the setup .exe; the Mac and Linux
// workflow publishes a .dmg for Apple silicon and one for Intel Macs, an AppImage and a .deb; the
// Android workflow publishes an .apk.
// The repo is private, so it needs GITHUB_RELEASES_TOKEN (read-only access to this repo's
// contents) set on Vercel.
//   /api/download                  -> redirects to a short-lived link to the newest Windows setup .exe
//   /api/download?os=mac-arm       -> the newest Mac .dmg for Apple silicon (M1 and later)
//   /api/download?os=mac-intel     -> the newest Mac .dmg for Intel Macs
//   /api/download?os=linux         -> the newest Linux AppImage
//   /api/download?os=linux-deb     -> the newest Linux .deb (Debian, Ubuntu, Mint...)
//   /api/download?os=android       -> the newest Android .apk
//   ...&info=1   -> { ok, os, name, size, version, published } for the page
//   ...&url=1    -> the same plus { url } so the page can show live progress
//   /api/download?all=1            -> { ok, items: { windows: {...} | null, 'mac-arm': ..., ... } }
// DOWNLOAD_URL, if set, overrides the Windows download with a fixed link.
'use strict';

const REPO = process.env.GITHUB_RELEASES_REPO || 'splitedit/tandem';

const KINDS = {
  windows: { label: 'Windows installer', match: [/setup\.exe$/i, /\.exe$/i] },
  'mac-arm': { label: 'Mac (Apple silicon) app', match: [/(aarch64|arm64)\.dmg$/i] },
  'mac-intel': { label: 'Mac (Intel) app', match: [/(x64|x86_64|amd64|intel)\.dmg$/i] },
  linux: { label: 'Linux AppImage', match: [/\.AppImage$/i] },
  'linux-deb': { label: 'Linux .deb package', match: [/\.deb$/i] },
  android: { label: 'Android app', match: [/\.apk$/i] },
};

let listCache = { at: 0, list: null };

function send(res, code, body, extra) {
  res.statusCode = code;
  res.setHeader('content-type', 'application/json; charset=utf-8');
  res.setHeader('cache-control', 'no-store');
  for (const [k, v] of Object.entries(extra || {})) res.setHeader(k, v);
  res.end(JSON.stringify(body));
}

async function releases(token) {
  if (listCache.list && Date.now() - listCache.at < 60 * 1000) return listCache.list;
  const r = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=100`, {
    headers: { authorization: `Bearer ${token}`, accept: 'application/vnd.github+json', 'user-agent': 'tandem-site' },
  });
  if (!r.ok) throw new Error(`GitHub said ${r.status}`);
  // GitHub's own order goes by the tag's letters (build-9 before build-10), so sort by date here.
  const list = (await r.json()).sort((a, b) => String(b.published_at || '').localeCompare(String(a.published_at || '')));
  listCache = { at: Date.now(), list };
  return list;
}

function pick(list, os) {
  const kind = KINDS[os];
  for (const rel of list) {
    if (rel.draft) continue;
    for (const re of kind.match) {
      const asset = (rel.assets || []).find((a) => re.test(a.name));
      if (asset) return { asset, version: rel.name || rel.tag_name, tag: rel.tag_name, published: rel.published_at };
    }
  }
  return null;
}

async function newest(token, os) {
  const rel = pick(await releases(token), os);
  if (!rel) throw new Error(`No release has a ${KINDS[os].label} yet.`);
  return rel;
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
  const os = KINDS[q.get('os')] ? q.get('os') : 'windows';
  const fixed = process.env.DOWNLOAD_URL;
  if (fixed && os === 'windows' && !q.has('all')) {
    if (q.has('info') || q.has('url')) return send(res, 200, { ok: true, os, name: process.env.DOWNLOAD_NAME || 'tandem-setup.exe', size: Number(process.env.DOWNLOAD_SIZE || 0), version: process.env.DOWNLOAD_VERSION || '', url: fixed });
    res.statusCode = 302; res.setHeader('location', fixed); res.setHeader('cache-control', 'no-store'); return res.end();
  }
  const token = process.env.GITHUB_RELEASES_TOKEN || process.env.GITHUB_TOKEN;
  if (!token) return send(res, 503, { ok: false, error: 'The download isn\u2019t ready yet. Check back soon.', detail: 'Set GITHUB_RELEASES_TOKEN on Vercel.' });
  try {
    if (q.has('all')) {
      const list = await releases(token);
      const items = {};
      for (const k of Object.keys(KINDS)) {
        const rel = pick(list, k);
        items[k] = rel ? { name: rel.asset.name, size: rel.asset.size, version: rel.version, published: rel.published } : null;
      }
      return send(res, 200, { ok: true, items }, { 'cache-control': 'public, max-age=60' });
    }
    const rel = await newest(token, os);
    const meta = { ok: true, os, name: rel.asset.name, size: rel.asset.size, version: rel.version, tag: rel.tag, published: rel.published };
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
