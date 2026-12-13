// POST {transcript, foreground, windows, ui_tree, screenshot_jpeg_b64}
//   -> {say, agents: [{name, window, launch, goal}]}
// Decides whether the request needs agents at all, and if so splits it into one agent per app.
'use strict';
const { visionOn, allowed, readJson, send, claudeJson, imageBlock, pickModel, noDash } = require('./_lib');
const { research } = require('./_research');
const { recentRuns } = require('./_memory');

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
Searching a named site works the same way: "search YouTube for lofi beats", "find running shoes on
Amazon" -> put the site's own search address in "open", for example
https://www.youtube.com/results?search_query=lofi+beats or https://www.amazon.com/s?k=running+shoes,
and return "agents": []. Use an agent only when the job needs real clicking after the page opens.
A search COMMAND ("search how to lose a guy in 10 days", "look up best laptops", "google X") is not a
question for you to answer: the person wants the browser to show the results. Put the Google search
address in "open", for example https://www.google.com/search?q=how+to+lose+a+guy+in+10+days, return
"agents": [] and never answer it in "say". Never open extra tabs.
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
Use the conversation so far to understand follow-ups such as "now do the same in the other one".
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
             "goal": "a complete, standalone instruction for this agent, including any text it must type"}]}

Rules: never plan anything that sends money, enters passwords, or deletes the person's files
unless they clearly asked; agents will still ask the person before sending, paying, deleting,
publishing or installing. Prefer windows that are already open.

Write like a careful person: complete sentences with proper punctuation. Never use em dashes or en dashes (the long dash characters) in anything you write. Use a comma, a full stop, a colon or brackets instead.`;

module.exports = async (req, res) => {
  if (!allowed(req, res)) return;
  try {
    const b = await readJson(req);
    const content = [];
    if (b.screenshot_jpeg_b64) content.push(imageBlock(b.screenshot_jpeg_b64));
    const recent = await recentRuns(6);
    content.push({
      type: 'text',
      text:
        (recent.length
          ? 'Recent jobs from memory (newest first). Use them for "do that again" or "like before", and if the same job FAILED, plan a different approach instead of repeating it:\n' + recent.join('\n') + '\n\n'
          : '') +
        (Array.isArray(b.previous) && b.previous.length ? 'Conversation so far (oldest first):\n' + b.previous.slice(-8).join('\n') + '\n\n' : '') +
        'Request: ' + String(b.transcript || '').slice(0, 2000) +
        '\n\nWindow in front: ' + String(b.foreground || '') +
        '\n\nOpen windows:\n- ' + (Array.isArray(b.windows) ? b.windows.slice(0, 30).join('\n- ') : '') +
        '\n\nControls of the window in front:\n' + String(b.ui_tree || '').slice(0, 20000),
    });
    const plan = await claudeJson({ model: pickModel('plan'), system: SYSTEM, content, maxTokens: 700 });
    const q = typeof plan.research === 'string' && plan.research.trim() && plan.research.trim().toLowerCase() !== 'null' ? plan.research.trim() : null;
    if (q) {
      const r = await research(q, Array.isArray(b.previous) ? b.previous : []);
      return send(res, 200, { say: r.say || 'I could not find that.', open: r.open, agents: [], researched: true, found: r.found, vision: visionOn() });
    }
    const agents = Array.isArray(plan.agents) ? plan.agents.slice(0, 4) : [];
    const open = typeof plan.open === 'string' && plan.open.trim() && plan.open.trim().toLowerCase() !== 'null' ? plan.open.trim() : null;
    const clean = agents.map((a) => (a && typeof a === 'object' ? { ...a, name: noDash(a.name), goal: noDash(a.goal) } : a));
    send(res, 200, { say: noDash(plan.say), open, agents: clean, vision: visionOn() });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
