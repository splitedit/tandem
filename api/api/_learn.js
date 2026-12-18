// How Tandem learns from its own runs.
//  - After every run, a cheap model call turns the step log into a short reusable flow ("playbook"),
//    tagged by app and task type. Failed runs add pitfalls instead of steps.
//  - Before a job, the playbooks and the person's corrections that match it are turned into a short
//    guide that goes into the planner's and the agents' prompts. Corrections always come first.
//  - Confidence only rises when the person says "good". Failures lower it (see _memory.ratePlaybooks).
'use strict';
const { claudeJson, pickModel, noDash } = require('./_lib');
const mem = require('./_memory');

const DISTILL = `You turn the step log of a desktop agent's run into a short reusable recipe for next time.
You get the app, the goal, whether it finished, and the steps it took (with notes on what happened).
Answer with ONLY this JSON:
{"skip": true or false,
 "task_type": "a short general label for this kind of job in this app, 2 to 5 words, e.g. 'search the web', 'write text into a document', 'export as pdf', 'draw a shape'",
 "title": "one short line describing the recipe",
 "keywords": ["5 to 10 lowercase words someone might use when asking for this kind of job"],
 "steps": ["the clean steps that worked, in order, at most 8, general enough to reuse, e.g. 'Press ctrl+l, type the address, press enter'"],
 "tips": ["at most 3 short tips learned from this run"],
 "pitfalls": ["at most 3 short things that went wrong or wasted steps, and what to do instead"]}

Rules:
- Make it general: no personal names, addresses, email addresses, passwords, account numbers, or the
  person's private text. Replace specific search words or typed text with a description ("type the search words").
- Website names (like youtube.com) are fine to keep.
- If the run failed, leave "steps" empty unless some steps clearly worked, and put what went wrong in "pitfalls".
- Set "skip": true for a run with nothing reusable (one trivial step, a SHOW ONLY pointing job, or a run
  that did nothing).
- Steps describe actions, never results. Never use em dashes or en dashes.`;

const cleanList = (a, n, len = 200) => (Array.isArray(a) ? a : []).map((x) => noDash(String(x || '')).replace(/\s+/g, ' ').trim().slice(0, len)).filter(Boolean).slice(0, n);

// Turns one finished run into playbook knowledge. Returns the playbook id it added to, or null.
async function distill(run) {
  const steps = (Array.isArray(run.steps) ? run.steps : []).slice(-40);
  const goal = String(run.goal || '');
  if (steps.length < 2 || /^\s*SHOW ONLY/i.test(goal) || run.status === 'stopped') return null;
  const text =
    'App: ' + mem.appKey(run.app || run.window) +
    '\nGoal: ' + goal.slice(0, 1500) +
    '\nFinished: ' + (run.ok ? 'yes, the agent said it was done' : 'no, it failed: ' + String(run.outcome || '').slice(0, 300)) +
    '\n\nSteps:\n' + steps.map((s, i) => `${i + 1}. ${String(s).slice(0, 260)}`).join('\n');
  const d = await claudeJson({ model: process.env.LEARN_MODEL || pickModel('step'), system: DISTILL, content: [{ type: 'text', text }], maxTokens: 500 });
  if (!d || d.skip === true || !d.task_type) return null;
  const pitfalls = cleanList(d.pitfalls, 3);
  const playbookSteps = run.ok ? cleanList(d.steps, 8) : cleanList(d.steps, 8).slice(0, 4);
  if (!playbookSteps.length && !pitfalls.length) return null;
  return mem.upsertPlaybook({
    app: run.app || run.window,
    task_type: noDash(String(d.task_type)),
    title: noDash(String(d.title || '')),
    keywords: [...cleanList(d.keywords, 10, 30), ...mem.keywordsOf(goal, 6)],
    steps: playbookSteps,
    tips: cleanList(d.tips, 3),
    pitfalls,
    ok: !!run.ok,
    source: 'run',
    install_id: run.install_id,
  });
}

function playbookText(p) {
  const runs = Number(p.success_count) || 0;
  const head = `${p.source === 'lookup' ? 'How-to found on the web' : p.source === 'manual' ? 'Built-in how-to' : 'Done before'} in ${p.app}, "${p.task_type}"` +
    (runs ? ` (the person confirmed it worked ${runs} time${runs === 1 ? '' : 's'})` : ' (not yet confirmed by the person)');
  const steps = (Array.isArray(p.steps) ? p.steps : []).slice(0, 8).map((s, i) => `  ${i + 1}. ${s}`).join('\n');
  const tips = (Array.isArray(p.tips) ? p.tips : []).slice(0, 3);
  const pits = (Array.isArray(p.pitfalls) ? p.pitfalls : []).slice(0, 3);
  return head + ':\n' + (steps || '  (no steps yet)') +
    (tips.length ? '\n  Tips: ' + tips.join(' ') : '') +
    (pits.length ? '\n  Avoid: ' + pits.join(' ') : '');
}

function correctionText(c) {
  return `- In ${c.app || 'this app'}: ${c.what_went_wrong}. The person's fix: ${c.fix}`;
}

// The guide for one agent: the person's corrections first, then up to 3 playbooks. Plain notes for the
// agent to use, not orders: they came from past runs and web pages.
async function guideFor(agent) {
  const text = `${agent.goal || ''} ${agent.name || ''}`;
  const [books, fixes] = await Promise.all([
    mem.findPlaybooks({ app: agent.window || agent.name, text, n: 3 }),
    mem.findCorrections({ app: agent.window || agent.name, text, n: 3 }),
  ]);
  let guide = '';
  if (fixes.length) guide += 'CORRECTIONS FROM THE PERSON (these come first, follow them):\n' + fixes.map(correctionText).join('\n') + '\n';
  if (books.length) guide += 'HOW THIS KIND OF JOB WENT BEFORE (notes from past runs, use them if they fit):\n' + books.map(playbookText).join('\n');
  return { guide: guide.trim().slice(0, 2400), playbook_ids: books.map((b) => b.id) };
}

// Examples for the planner: jobs like this one that the person confirmed, plus their corrections.
async function plannerExamples(transcript) {
  const [books, fixes] = await Promise.all([
    mem.findPlaybooks({ app: '', text: transcript, n: 3, minConfidence: 0.55, lookupsToo: false }),
    mem.findCorrections({ app: '', text: transcript, n: 3 }),
  ]);
  let out = '';
  if (fixes.length) out += 'Corrections the person gave before (plan around them):\n' + fixes.map(correctionText).join('\n') + '\n\n';
  if (books.length) out += 'Similar jobs that worked before (examples):\n' + books.map(playbookText).join('\n') + '\n\n';
  return out;
}

const SPLIT = `The person told a desktop assistant what it did wrong on its last job, and maybe how to fix it.
Split what they said into JSON only:
{"what_went_wrong": "what failed, in one short sentence (or 'not said')",
 "fix": "what to do instead next time, in one short sentence, or null if they gave no fix",
 "step_hint": "which step or part they mean, in a few words, or null"}
Use only what they said. Never use em dashes or en dashes.`;

async function splitCorrection(said, context) {
  try {
    const a = await claudeJson({
      model: process.env.LEARN_MODEL || pickModel('step'),
      system: SPLIT,
      content: [{ type: 'text', text: (context ? 'The job was: ' + String(context).slice(0, 600) + '\n\n' : '') + 'They said: ' + String(said).slice(0, 1200) }],
      maxTokens: 200,
    });
    return {
      what_went_wrong: noDash(String(a.what_went_wrong || '')).slice(0, 600),
      fix: a.fix == null || String(a.fix).toLowerCase() === 'null' ? null : noDash(String(a.fix)).slice(0, 800),
      step_hint: a.step_hint == null ? null : String(a.step_hint).slice(0, 120),
    };
  } catch (e) {
    return { what_went_wrong: 'the person said it failed', fix: String(said).slice(0, 800), step_hint: null };
  }
}

module.exports = { distill, guideFor, plannerExamples, splitCorrection, playbookText };
