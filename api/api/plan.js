// POST {transcript, foreground, windows, ui_tree, screenshot_jpeg_b64}
//   -> {say, agents: [{name, window, launch, goal}]}
// Decides whether the request needs agents at all, and if so splits it into one agent per app.
'use strict';
const { allowed, readJson, send, claudeJson, imageBlock, pickModel, noDash } = require('./_lib');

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
Use the conversation so far to understand follow-ups such as "now do the same in the other one".
Keep "say" very short (at most 8 words) when you act, and a short spoken-style answer to a question.

Answer with ONLY this JSON:
{"say": "short line shown to the person, e.g. 'On it'",
 "open": "what to open right away, or null",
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
    content.push({
      type: 'text',
      text:
        (Array.isArray(b.previous) && b.previous.length ? 'Conversation so far (oldest first):\n' + b.previous.slice(-8).join('\n') + '\n\n' : '') +
        'Request: ' + String(b.transcript || '').slice(0, 2000) +
        '\n\nWindow in front: ' + String(b.foreground || '') +
        '\n\nOpen windows:\n- ' + (Array.isArray(b.windows) ? b.windows.slice(0, 30).join('\n- ') : '') +
        '\n\nControls of the window in front:\n' + String(b.ui_tree || '').slice(0, 20000),
    });
    const plan = await claudeJson({ model: pickModel('plan'), system: SYSTEM, content, maxTokens: 700 });
    const agents = Array.isArray(plan.agents) ? plan.agents.slice(0, 4) : [];
    const open = typeof plan.open === 'string' && plan.open.trim() && plan.open.trim().toLowerCase() !== 'null' ? plan.open.trim() : null;
    const clean = agents.map((a) => (a && typeof a === 'object' ? { ...a, name: noDash(a.name), goal: noDash(a.goal) } : a));
    send(res, 200, { say: noDash(plan.say), open, agents: clean });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
