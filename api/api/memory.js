// POST {op, ...} -> {ok, ...}. Everything the app saves goes through here (fire and forget from the app).
//   op "run" (or no op)  a finished agent run: {agent, window, goal, ok, status, outcome, steps[], job_uid, run_uid,
//                        failed_step, mode, app, playbook_ids[]}. Saved, then distilled into a playbook.
//   op "step"            one action: {run_uid, job_uid, agent, step_no, window_title, url, screen_fp, action{}, result, note}
//   op "tasks"           a run's task list: {run_uid, job_uid, tasks: [{position, kind, title, status, depends_on, result}]}
//   op "app"             an app was used: {name, window, kind: browser|native|web}
//   op "app_get"         what any Tandem PC learned about an app: {app, version, lang} -> {found, knowledge}
//   op "app_put"         share what this PC learned: {app, version, lang, items[], help[], shortcuts[{say, keys}]}
//   op "feedback"        the person said "good" right after a job: {job_uid}. Also sent with auto: true when a job
//                        finished done and no correction came within 2 minutes (counted the same as "good").
//   op "correction"      the person said what went wrong: {job_uid, text, attach: true when it explains an earlier Esc}.
//                        With no job_uid (no job finished recently, or the app restarted), it goes with the newest
//                        run saved, or with no run when there is none.
// Saved to Supabase when it is set up; otherwise everything answers {ok: true, stored: false}.
'use strict';
const { allowed, readJson, send } = require('./_lib');
const mem = require('./_memory');
const learn = require('./_learn');

async function onRun(b) {
  const used = (Array.isArray(b.playbook_ids) ? b.playbook_ids : []).map(Number).filter(Number.isFinite);
  const status = ['done', 'failed', 'stopped'].includes(b.status) ? b.status : b.ok ? 'done' : 'failed';
  let learned = null;
  try {
    learned = await learn.distill({ ...b, status });
  } catch (e) {
    console.log('distill failed:', e.message || e);
  }
  const ids = learned ? [...used, learned] : used;
  await mem.saveRun({ ...b, status }, { playbook_ids: ids });
  if (status !== 'done') {
    // A failure lowers confidence in every playbook it leaned on.
    await mem.ratePlaybooks(ids, false).catch(() => {});
  }
  if (status === 'stopped') {
    // Esc with no explanation yet: saved as "failed, reason unknown". The person's next sentence,
    // if it sounds like a fix, is attached to this (op "correction" with attach: true).
    await mem.addCorrection({
      job_uid: b.job_uid,
      run_uid: b.run_uid,
      app: b.app || b.window,
      goal: b.goal,
      step_no: b.failed_step,
      what_went_wrong: 'failed, reason unknown (stopped with Esc at step ' + (b.failed_step || '?') + ')',
      fix: null,
      playbook_id: learned || used[0],
      install_id: b.install_id,
    });
  }
  return { stored: true, playbook_id: learned };
}

async function onFeedback(b) {
  const runs = await mem.runsOfJob(b.job_uid);
  if (!runs.length) return { stored: false, reason: 'no such job' };
  if (b.auto) console.log('auto success: no correction within 2 minutes for job', b.job_uid);
  const now = new Date().toISOString();
  await mem.patch('tandem_runs', `job_uid=eq.${encodeURIComponent(b.job_uid)}`, { rating: 'good', rated_at: now, ok: true, status: 'done' });
  await mem.ratePlaybooks(runs.flatMap((r) => r.playbook_ids || []), true);
  return { stored: true, runs: runs.length };
}

async function onCorrection(input) {
  let b = input;
  const said = String(b.text || '').trim();
  if (!said) return { stored: false };
  let runs = b.job_uid ? await mem.runsOfJob(b.job_uid) : [];
  if (b.job_uid && !runs.length) {
    // The person can explain faster than the stopped run is saved: give the save a moment.
    await new Promise((r) => setTimeout(r, 4000));
    runs = await mem.runsOfJob(b.job_uid);
  }
  if (!runs.length) {
    // No job to go with: the newest run saved, so the correction still has a goal and an app.
    const latest = await mem.latestRun(b.install_id).catch(() => null);
    if (latest) {
      b = { ...b, job_uid: latest.job_uid || null, attach: false };
      runs = latest.job_uid ? await mem.runsOfJob(latest.job_uid).catch(() => [latest]) : [latest];
      if (!runs.length) runs = [latest];
    }
  }
  // The run that went wrong: the failed or stopped one, else the last one of the job.
  const run = runs.find((r) => r.status !== 'done') || runs[runs.length - 1] || null;
  const split = await learn.splitCorrection(said, run ? run.goal : '');
  const playbook = run && Array.isArray(run.playbook_ids) && run.playbook_ids.length ? run.playbook_ids[run.playbook_ids.length - 1] : null;
  if (b.attach) {
    const open = await mem.openUnknownCorrection(b.job_uid);
    if (open) {
      await mem.patch('tandem_corrections', `id=eq.${open.id}`, {
        fix: split.fix || said.slice(0, 800),
        what_went_wrong: split.what_went_wrong && split.what_went_wrong !== 'not said' ? split.what_went_wrong : 'stopped with Esc',
        updated_at: new Date().toISOString(),
      });
      if (open.playbook_id) await mem.addPitfall(open.playbook_id, split.fix || said);
      return { stored: true, attached: open.id };
    }
  }
  await mem.addCorrection({
    job_uid: b.job_uid,
    run_uid: run ? run.run_uid : null,
    app: run ? run.app : null,
    goal: run ? run.goal : null,
    step_no: run ? run.failed_step : null,
    what_went_wrong: split.what_went_wrong && split.what_went_wrong !== 'not said' ? split.what_went_wrong : 'the person said it failed',
    fix: split.fix,
    task_type: split.step_hint,
    playbook_id: playbook,
    install_id: b.install_id,
  });
  if (runs.length && b.job_uid) {
    await mem.patch('tandem_runs', `job_uid=eq.${encodeURIComponent(b.job_uid)}`, { rating: 'corrected', rated_at: new Date().toISOString(), ok: false, status: 'failed' });
    await mem.ratePlaybooks(runs.flatMap((r) => r.playbook_ids || []), false);
  }
  if (playbook && split.fix) await mem.addPitfall(playbook, split.fix);
  return { stored: true };
}

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    if (!mem.enabled()) return send(res, 200, { ok: true, stored: false, found: false });
    const b = await readJson(req);
    const op = String(b.op || 'run');
    let out;
    if (op === 'run') out = await onRun(b);
    else if (op === 'step') out = (await mem.logStep(b), { stored: true });
    else if (op === 'tasks') out = (await mem.saveTasks(b), { stored: true });
    else if (op === 'app') out = (await mem.touchApp(b), { stored: true });
    else if (op === 'app_get') {
      const k = await mem.getAppKnowledge(b);
      out = k ? { found: true, knowledge: k } : { found: false };
    } else if (op === 'app_put') out = (await mem.putAppKnowledge(b), { stored: true });
    else if (op === 'feedback') out = await onFeedback(b);
    else if (op === 'correction') out = await onCorrection(b);
    else return send(res, 400, { error: 'unknown op' });
    send(res, 200, { ok: true, ...out });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
