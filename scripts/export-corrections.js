#!/usr/bin/env node
// Writes CORRECTIONS.md from the tandem_corrections table: everything the person told Tandem it got
// wrong, grouped by status (open, fixed, verified) and app, so the fixes can be worked into the app.
//
//   SUPABASE_URL=... SUPABASE_SERVICE_KEY=... node scripts/export-corrections.js
//   node scripts/export-corrections.js --out docs/CORRECTIONS.md
//   node scripts/export-corrections.js --fixed 1.4.0 12,13     mark corrections 12 and 13 fixed in version 1.4.0
//   node scripts/export-corrections.js --verified 12           mark correction 12 verified (checked in a real run)
//
// Needs Node 20 or newer (built-in fetch). Reads the same two variables the server uses.
'use strict';
const fs = require('fs');

const base = String(process.env.SUPABASE_URL || '').trim().replace(/\/+$/, '');
const key = String(process.env.SUPABASE_SERVICE_KEY || '').trim();
if (!base || !key) {
  console.error('Set SUPABASE_URL and SUPABASE_SERVICE_KEY first.');
  process.exit(1);
}

async function api(path, init = {}) {
  const r = await fetch(`${base}/rest/v1/${path}`, {
    ...init,
    headers: { apikey: key, authorization: `Bearer ${key}`, 'content-type': 'application/json', ...(init.headers || {}) },
  });
  if (!r.ok) throw new Error(`Supabase said ${r.status}: ${(await r.text()).slice(0, 300)}`);
  return r.status === 204 ? null : r.json();
}

const args = process.argv.slice(2);
const flag = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args.slice(i + 1) : null;
};
const ids = (s) => String(s || '').split(',').map((x) => Number(x.trim())).filter((x) => Number.isInteger(x) && x > 0);

async function mark() {
  const fixed = flag('--fixed');
  const verified = flag('--verified');
  const now = new Date().toISOString();
  if (fixed) {
    const [version, list] = fixed;
    const which = ids(list);
    if (!version || !which.length) throw new Error('Use: --fixed <version> <id,id,...>');
    await api(`tandem_corrections?id=in.(${which.join(',')})`, {
      method: 'PATCH',
      headers: { prefer: 'return=minimal' },
      body: JSON.stringify({ status: 'fixed', fixed_in_version: version, updated_at: now }),
    });
    console.log(`Marked ${which.join(', ')} fixed in ${version}.`);
  }
  if (verified) {
    const which = ids(verified[0]);
    if (!which.length) throw new Error('Use: --verified <id,id,...>');
    await api(`tandem_corrections?id=in.(${which.join(',')})`, {
      method: 'PATCH',
      headers: { prefer: 'return=minimal' },
      body: JSON.stringify({ status: 'verified', updated_at: now }),
    });
    console.log(`Marked ${which.join(', ')} verified.`);
  }
}

const clean = (s) => String(s == null ? '' : s).replace(/\s+/g, ' ').trim();

async function main() {
  await mark();
  const rows = await api('tandem_corrections?select=id,created_at,app,task_type,step_no,goal,what_went_wrong,fix,status,fixed_in_version,run_uid&order=created_at.desc&limit=1000');
  const outPath = (flag('--out') || [])[0] || 'CORRECTIONS.md';
  const groups = { open: [], fixed: [], verified: [] };
  for (const r of rows) (groups[r.status] || groups.open).push(r);
  let md = '# Tandem corrections\n\n';
  md += `Exported ${new Date().toISOString().slice(0, 16).replace('T', ' ')} UTC. ${rows.length} in total: ` +
    `${groups.open.length} open, ${groups.fixed.length} fixed, ${groups.verified.length} verified.\n\n`;
  md += 'Each entry is what the person said went wrong and their fix. "Reason unknown" means the run was stopped with Esc and no explanation followed.\n';
  const titles = { open: 'Open', fixed: 'Fixed (waiting to be verified)', verified: 'Verified' };
  for (const status of ['open', 'fixed', 'verified']) {
    const list = groups[status];
    md += `\n## ${titles[status]} (${list.length})\n`;
    if (!list.length) {
      md += '\nNone.\n';
      continue;
    }
    const byApp = {};
    for (const r of list) (byApp[r.app || 'unknown app'] = byApp[r.app || 'unknown app'] || []).push(r);
    for (const app of Object.keys(byApp).sort()) {
      md += `\n### ${app}\n\n`;
      for (const r of byApp[app]) {
        md += `- **#${r.id}** (${String(r.created_at).slice(0, 10)}${r.step_no != null ? `, step ${r.step_no}` : ''}${r.fixed_in_version ? `, fixed in ${r.fixed_in_version}` : ''})\n`;
        if (r.goal) md += `  - Job: ${clean(r.goal).slice(0, 300)}\n`;
        md += `  - What went wrong: ${clean(r.what_went_wrong)}\n`;
        md += `  - Fix: ${r.fix ? clean(r.fix) : 'not given yet'}\n`;
        if (r.task_type) md += `  - Part: ${clean(r.task_type)}\n`;
        if (r.run_uid) md += `  - Run: ${r.run_uid}\n`;
      }
    }
  }
  fs.writeFileSync(outPath, md);
  console.log(`Wrote ${outPath} (${rows.length} corrections).`);
}

main().catch((e) => {
  console.error(e.message || e);
  process.exit(1);
});
