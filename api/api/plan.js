// POST {transcript, foreground, windows, ui_tree, screenshot_jpeg_b64}
//   -> {say, agents: [{name, window, launch, goal, mode, depends_on, guide, playbook_ids}]}
// Decides whether the request needs agents at all, and if so splits it into one agent per app.
// Agents can run in stages: an agent with depends_on waits for those agents and gets their results
// (for example Notepad waits for the Chrome research and writes its summary).
'use strict';
const workflows = require('./_workflows');
const { visionOn, allowed, readJson, send, claudeJson, groqJson, imageBlock, pickModel, noDash } = require('./_lib');
const { research } = require('./_research');
const { recentRuns, enabled } = require('./_memory');
const { guideFor, plannerExamples } = require('./_learn');
const { howTo, howToText } = require('./_howto');

const SYSTEM = `You are the planner inside Tandem, a voice assistant that lives on a Windows PC.
The person held the Windows key and spoke a request. You get what they said, the window they
were in, the titles of every open window, that window's UI Automation controls, and a screenshot.

Decide:
- If it is a question or needs no action on the computer, answer it in "say" (one or two short
  sentences) and return "agents": [].
- Otherwise plan agents. One agent per app or window, at most 4, only as many as the job needs.
  Each agent works inside one window at the same time as the others.

Fast path: if the request is only to open a website, app or file ("open GitHub", "go to YouTube",
"launch Notepad"), put it in "open" (a full https URL, a program name such as notepad, or a file
path) and return "agents": []. That is instant, so always prefer it over an agent for plain opening.
But when the request asks for anything after opening (draw, type, write, work out, tell me, read, find,
change a setting), "open" alone does NOT do it: plan an agent for that app with the whole job as its goal.
Never open a terminal, Command Prompt, PowerShell or Windows Terminal window to start an app: put the
app's own name in "open" or in an agent's "launch".
Searching a named site works the same way: "search YouTube for lofi beats", "find running shoes on
Amazon" -> put the site's own search address in "open", for example
https://www.youtube.com/results?search_query=lofi+beats or https://www.amazon.com/s?k=running+shoes,
and return "agents": []. Use an agent only when the job needs real clicking after the page opens.
A search COMMAND ("search how to lose a guy in 10 days", "look up best laptops", "google X") is not a
question for you to answer: the person wants the browser to show the results. Put the Google search
address in "open", for example https://www.google.com/search?q=how+to+lose+a+guy+in+10+days, return
"agents": [] and never answer it in "say". Never open extra tabs.
FOLLOW-UPS ACT WHERE THE PERSON IS. When the request names no app, site, browser or tab, it is about the
window in front and the conversation so far, never a fresh start. "search burna boy" while the window in
front is YouTube (or the conversation just opened YouTube) means search YouTube itself, in that same tab:
plan ONE agent with "window" set to that browser window's title, "launch" null, and a goal like "In the
YouTube tab that is open, search for burna boy using YouTube's own search box. Do not open a new tab." The
same in any app: "type hello" types in the app in front, "make it bold" acts in the document in front,
"play the first one" acts on the page in front, "go back", "scroll down", "click X" act in the window in
front. Only use Google or a new tab when the person says so ("google it", "new tab").
BUT if the person names the browser or a tab ("open Chrome and search X", "search X in Chrome", "open a
new tab and search X"), they want to watch it being done: plan ONE agent for the browser, not "open".
Example agent: {"name":"Chrome","window":"Chrome","launch":"chrome","goal":"Search Google for how to lose
a guy in 10 days. Press ctrl+l, type the search words, press enter. Do nothing else."}. For "a new tab"
add "Press ctrl+t once first (one new tab only)." to the goal; otherwise use the tab that is open.
Show-me path: if the person wants to be SHOWN or guided in the app in front of them, not to have it done
("where is the export button", "show me how to add a layer", "how do I trim a clip here", "point to the
save icon"), plan ONE agent for that app (its window title) whose goal starts with "SHOW ONLY, do not
click or type:" and then says what to show. The agent will fly its cursor to the right control and say
one short instruction. Questions about the world, not about the app in front, still use the web path.
Web path: only if the person ASKS a factual question about the world (dates, prices, news, release dates,
facts that may have changed), or asks for a download link or a website for something, put a short web search query in "research" and return
"agents": []. The server then searches the web, reads the pages and answers with real sources, which
is far faster and more reliable than an agent scrolling a browser. Never answer such questions from
memory, and never plan a browser agent just to search.
Research-and-write path: when the person asks you to RESEARCH a topic and write it up, put it in a document
or Notepad, compare several sources, or asks for a deep dive, thorough research or "everything about"
something, plan a browser research agent plus a writer agent that waits for it:
 1. {"name":"Chrome","window":"Chrome","launch":"chrome","mode":"standard","depends_on":null,
     "goal":"RESEARCH: the topic in a few clear words"}
 2. {"name":"Notepad","window":"Notepad","launch":"notepad","mode":null,"depends_on":"Chrome",
     "goal":"Write the research summary about the topic into this document. {{RESEARCH}}"}
 The research agent searches, opens the sources it chooses, reads each page and keeps notes; Tandem then
 writes the summary and hands it to the writer, which replaces {{RESEARCH}}. Use the writing app the person
 named (Notepad, Word, a Google Doc in the browser...); if they named none, use Notepad. "mode" is
 "quick" when they ask for something quick or brief (about 3 sources), "deep" for a deep dive, thorough or
 comprehensive research or "everything about" (15 to 20 sources), and "standard" otherwise (6 to 8 sources,
 the usual for "research X and write it up"). A plain factual question still uses the web path above.
Staged agents in general: when one agent needs another agent's result, give it "depends_on" with that
agent's name; it starts only after that agent has finished. When it needs several agents' results, name
them all, separated by commas ("YouTube, Wikipedia"): a note or message built from what other agents find
always waits for every one of them. An agent may wait for one that itself waits (Calculator waits for
YouTube and Wikipedia, Notepad for Calculator, Telegram for Notepad). Otherwise "depends_on" is null and
agents run side by side.
Use the conversation so far to understand follow-ups such as "now do the same in the other one".
The person talks to Tandem out loud and their words reach you through speech recognition, so you do hear
them. Never say you can't hear audio or can only see the screen. If they ask "can you hear me?" or "did
you hear me?", "say" is "Yes, I'm listening." with "agents": []. Words can be misheard: read "you to" as
YouTube when it fits, and letters spelled out one by one as the word they spell.
Keep "say" very short (at most 8 words) when you act, and a short spoken-style answer to a question.
When you plan agents or open something, "say" describes what is about to happen ("Opening Notepad",
"Typing it now"). Never say it is done, found or finished: nothing has happened yet when you answer.
The conversation may show that Tandem has just opened an app a moment ago (for example "Tandem: Opened
Notepad."). It may still be starting, so it can be missing from the open windows. Use it anyway: set
the agent's "window" to its name and "launch" to null, so it is not opened a second time.

Answer with ONLY this JSON:
{"say": "short line shown to the person, e.g. 'On it'",
 "open": "what to open right away, or null",
 "research": "a web search query, or null",
 "agents": [{"name": "short role, e.g. Writer", "window": "a distinctive part of the window title to work in",
             "launch": "program, file or URL to open if that window is not open, else null",
             "mode": "quick|standard|deep for a RESEARCH agent, else null",
             "depends_on": "the name of the agent this one waits for (several: comma separated), else null",
             "goal": "a complete, standalone instruction for this agent, including any text it must type",
             "first": "the agent's whole job as keys and typing when it can be done that way, else null (see below)",
             "lookup": "a short how-to question for a quiet web search before the agent starts, else null (see below)"}]}

Look it up first: when an agent's job is in a desktop app or in Windows itself (a setting, an option, a
feature, a menu) and you are not completely sure of the exact menus, buttons or shortcuts, put a short how-to
question in "lookup" that names the app (or the system and its version) and the job, for example "change screen brightness in
Windows 11", "turn on dark mode in Windows 11", "export a video as mp4 in CapCut", "add page numbers in Word".
Tandem searches the web quietly before the agent starts and hands it the steps, so it does not guess or click
around. Write the question in general words: no names, file names, email addresses or text to type (they are
saved and shared), so "rename a file in File Explorer", not "rename report_final.docx". Most jobs in an app the person has never used before, and most Windows settings, need it. Leave it null
for typing or writing text, opening or searching a website, research agents, SHOW ONLY jobs you are sure about,
and jobs whose steps you know for certain (copy, paste, save, undo, a shortcut you are sure of), and when
"first" already does the whole job.

First move: when an agent's job can be done with keyboard shortcuts and typing in its window, give ALL of
it as "first", so it is done at once with no extra round trips: {"kind":"key","keys":"ctrl+l","then":[{"kind":"type","text":"github.com"},
{"kind":"key","keys":"enter"}],"finish":"Chrome shows github.com"}. Writing in a new Notepad is
{"kind":"type","text":"<the full text, already written>","then":[],"finish":"Notepad shows the text"}. "kind" is "key"
or "type"; "then" holds up to 8 follow-ups of kind "key", "type" (types into whatever has the focus after the keys)
or "wait". Put "finish" (what is on screen afterwards) only when these moves certainly complete the whole goal.
Never use "first" for anything that sends, pays, deletes, publishes or saves, for drawing (that needs the mouse),
or when you are not sure which window has the focus.

Rules: never plan anything that sends money, enters passwords, or deletes the person's files
unless they clearly asked; agents will still ask the person before sending, paying, deleting,
publishing or installing. Prefer windows that are already open.

Write like a careful person: complete sentences with proper punctuation. Never use em dashes or en dashes (the long dash characters) in anything you write. Use a comma, a full stop, a colon or brackets instead.`;


const MODES = ['quick', 'standard', 'deep'];

// The memory lookups around the planning call must never hold up the person: each gets a short
// time limit and the plan goes ahead without it when the database is slow (the timing log showed
// planning calls spending 1 to 2 seconds, and once 43 seconds, outside the AI).
const within = (p, ms, fallback) =>
  Promise.race([Promise.resolve(p).catch(() => fallback), new Promise((r) => setTimeout(() => r(fallback), ms))]);
// Recent jobs change slowly: read them at most every 20 seconds per server instance.
let recentCache = { at: 0, rows: [] };
async function recentQuick() {
  if (Date.now() - recentCache.at < 20000) return recentCache.rows;
  const rows = await within(recentRuns(6), 450, null);
  if (rows) recentCache = { at: Date.now(), rows };
  return rows || recentCache.rows;
}
const nul = (v) => (typeof v === 'string' && v.trim() && v.trim().toLowerCase() !== 'null' ? v.trim() : null);

// Cleans the planned agents: a research agent always has a mode, and depends_on names only other agents
// in the plan, one or several ("YouTube, Wikipedia"). Chains are fine (Notepad waits for Calculator, which
// waits for YouTube); a wait that would loop back round is dropped, so two agents never wait on each other.
// The planned first move: a shortcut or typing and up to 8 plain follow-ups (keys, typing, a wait), nothing that
// points at a control. Anything else is dropped and the agent asks for its first step as usual.
const RISKY_WORDS = /\b(send|pay|buy|delete|publish|post|save|submit|order|transfer)\b/i;
function firstMove(f) {
  if (!f || typeof f !== 'object') return null;
  const isKey = f.kind === 'key' && typeof f.keys === 'string' && f.keys.trim();
  const isType = f.kind === 'type' && typeof f.text === 'string' && f.text;
  if (!isKey && !isType) return null;
  const then = (Array.isArray(f.then) ? f.then : []).slice(0, 8).map((t) => {
    if (!t || typeof t !== 'object') return null;
    if (t.kind === 'key' && typeof t.keys === 'string' && t.keys.trim()) return { kind: 'key', keys: t.keys.slice(0, 40) };
    if (t.kind === 'type' && typeof t.text === 'string' && t.text) return { kind: 'type', text: t.text.slice(0, 2000) };
    if (t.kind === 'wait') return { kind: 'wait' };
    return null;
  });
  if (then.some((t) => t === null)) return null;
  if ((isType || then.some((t) => t.text)) && RISKY_WORDS.test(String(f.finish || ''))) return null;
  const out = isKey
    ? { kind: 'key', keys: f.keys.slice(0, 40), then, label: 'starting' }
    : { kind: 'type', text: f.text.slice(0, 4000), then, label: 'writing' };
  if (typeof f.finish === 'string' && f.finish.trim()) out.finish = noDash(f.finish).slice(0, 200);
  return out;
}

function tidyAgents(agents) {
  const out = agents
    .filter((a) => a && typeof a === 'object')
    .map((a) => {
      const goal = noDash(a.goal);
      let mode = nul(a.mode);
      mode = mode && MODES.includes(mode.toLowerCase()) ? mode.toLowerCase() : null;
      if (!mode && /^\s*research:/i.test(goal)) mode = 'standard';
      const first = firstMove(a.first);
      // A how-to question for the web, only for jobs done by clicking in an app (not research, not a job
      // the first move already finishes).
      let lookup = nul(a.lookup);
      if (lookup && (mode || (first && first.finish))) lookup = null;
      return { name: noDash(a.name), window: a.window, launch: nul(a.launch), goal, mode, depends_on: nul(a.depends_on), first, server: a.server === true, lookup: lookup ? lookup.slice(0, 200) : null };
    });
  const names = out.map((a) => String(a.name || '').toLowerCase());
  const deps = out.map(() => []);
  const reaches = (from, to, seen = new Set()) => {
    if (from === to) return true;
    if (seen.has(from)) return false;
    seen.add(from);
    return deps[from].some((d) => reaches(d, to, seen));
  };
  out.forEach((a, i) => {
    if (!a.depends_on) return;
    const want = a.depends_on.toLowerCase().replace(/ and /g, ',').split(/[,;&+/]/).map((w) => w.trim()).filter(Boolean);
    for (const w of want) {
      const j = names.indexOf(w);
      if (j < 0 || j === i || deps[i].includes(j) || reaches(j, i)) continue;
      deps[i].push(j);
    }
    a.depends_on = deps[i].length ? deps[i].map((j) => out[j].name).join(', ') : null;
  });
  return out;
}

// A question about the world, not a job on the PC: starts with a question word and names nothing to
// do on screen.
function plainQuestion(t) {
  const s = String(t || '').trim().toLowerCase().replace(/^(hey |okay |ok )?(tandem|remy)[, ]+/, '');
  if (!/^(what|what's|whats|who|who's|when|where|why|how|which|is|are|was|were|does|do|did|can|could|should|tell me)\b/.test(s)) return false;
  return !/\b(open|click|type|write|send|email|this|that|screen|window|tab|file|folder|my|search|play|save|close|download|install|research|compare)\b/.test(s);
}

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    const b = await readJson(req);
    const content = [];
    if (b.screenshot_jpeg_b64) content.push(imageBlock(b.screenshot_jpeg_b64));
    const transcript = String(b.transcript || '').slice(0, 2000);
    const [recent, examples, workflow] = await Promise.all([
      recentQuick(),
      enabled() ? within(plannerExamples(transcript), 500, '') : '',
      enabled() ? within(workflows.hintFor(transcript), 500, '') : '',
    ]);
    content.push({
      type: 'text',
      text:
        workflow +
        examples +
        (b.about ? 'About the person (their own words; use these when they fit, never repeat them back unasked):\n' + String(b.about).slice(0, 1500) + '\n\n' : '') +
        (recent.length
          ? 'Recent jobs from memory (newest first). Use them for "do that again" or "like before", and if the same job FAILED, plan a different approach instead of repeating it:\n' + recent.join('\n') + '\n\n'
          : '') +
        (Array.isArray(b.previous) && b.previous.length ? 'Conversation so far (oldest first):\n' + b.previous.slice(-8).join('\n') + '\n\n' : '') +
        (b.now ? 'Date and time on the person\'s PC now: ' + String(b.now).slice(0, 60) + '\n\n' : '') +
        (b.os ? 'This computer runs: ' + String(b.os).slice(0, 120) + '. Plan for this system and version: its own settings, menus and keys, and name it in any "lookup" question ("in Windows 10", "on macOS").\n\n' : '') +
        'Request: ' + transcript +
        '\n\nWindow in front: ' + String(b.foreground || '') +
        '\n\nOpen windows:\n- ' + (Array.isArray(b.windows) ? b.windows.slice(0, 30).join('\n- ') : '') +
        '\n\nControls of the window in front:\n' + String(b.ui_tree || '').slice(0, 20000),
    });
    const t0 = Date.now();
    // A plain question with no screen to look at ("what is the capital of Ghana") is answered by the
    // fast model on Groq when it is set up; anything else, or a Groq failure, goes to the main model.
    const plan = (!b.screenshot_jpeg_b64 && plainQuestion(transcript)
      ? await groqJson({ system: SYSTEM, content, maxTokens: 900 }, process.env.QUESTION_MODEL || 'openai/gpt-oss-120b')
      : null) || (await claudeJson({ model: pickModel('plan'), system: SYSTEM, content, maxTokens: 900 }));
    // The AI's own planning time, so the app can tell it apart from network time.
    const modelMs = Date.now() - t0;
    const q = typeof plan.research === 'string' && plan.research.trim() && plan.research.trim().toLowerCase() !== 'null' ? plan.research.trim() : null;
    if (q) {
      const r = await research(q, Array.isArray(b.previous) ? b.previous : []);
      return send(res, 200, { say: r.say || 'I could not find that.', open: r.open, agents: [], researched: true, found: r.found, vision: visionOn(), model_ms: modelMs });
    }
    const agents = Array.isArray(plan.agents) ? plan.agents.slice(0, 4) : [];
    // Research for a write-up is done on the server (a web search and the top pages read side by side)
    // unless the person asked to watch it in the browser or asked for a deep dive: seconds, not a minute.
    const watch = /\b(chrome|browser|show me|watch|let me see|in the tab|on screen)\b/i.test(transcript);
    for (const a of agents) {
      if (a && /^\s*research:/i.test(String(a.goal || '')) && a.mode !== 'deep' && !watch) a.server = true;
    }
    const open = typeof plan.open === 'string' && plan.open.trim() && plan.open.trim().toLowerCase() !== 'null' ? plan.open.trim() : null;
    const clean = tidyAgents(agents);
    // Each agent gets the person's corrections and the playbooks that match its job (best first), and,
    // when the planner was not sure how the job is done, the steps a quick web search found (a saved
    // answer from an earlier search when there is one, so a repeat costs no search). Both run side by
    // side; a search that takes too long is left out so the agent is not held up, and it is still saved
    // for next time when it finishes.
    if (clean.length) {
      const none = { guide: '', playbook_ids: [] };
      const t1 = Date.now();
      const [guides, hows] = await Promise.all([
        enabled() ? Promise.all(clean.map((a) => within(guideFor(a), 900, none))) : clean.map(() => none),
        Promise.all(
          clean.map((a) =>
            a.lookup ? within(howTo({ app: a.window || a.name, window: a.window, question: a.lookup, goal: a.goal, install_id: b.install_id, os: b.os }, { fast: true }), 7000, null) : null
          )
        ),
      ]);
      clean.forEach((a, i) => {
        let guide = guides[i].guide || '';
        const how = howToText(hows[i]);
        if (how) {
          // The how-to goes first: the agent reads at most about 2400 characters of notes.
          guide = how + (guide ? '\n\n' + guide.slice(0, Math.max(0, 2300 - how.length)) : '');
          a.looked_up = hows[i].cached ? 'saved' : 'web';
        } else if (a.lookup) {
          a.looked_up = 'none';
        }
        if (a.lookup) console.log(`LOOKUP ${a.looked_up} ${Date.now() - t1}ms: ${a.lookup}`);
        a.guide = guide || null;
        a.playbook_ids = [...(guides[i].playbook_ids || []), ...(hows[i] && hows[i].found && hows[i].playbook_id ? [hows[i].playbook_id] : [])];
      });
    }
    send(res, 200, { say: noDash(plan.say), open, agents: clean, vision: visionOn(), model_ms: modelMs });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
