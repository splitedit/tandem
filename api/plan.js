// POST {transcript, foreground, windows, ui_tree, screenshot_jpeg_b64}
//   -> {say, agents: [{name, window, launch, goal}]}
// Decides whether the request needs agents at all, and if so splits it into one agent per app.
'use strict';
const { allowed, readJson, send, claudeJson, imageBlock } = require('./_lib');

const SYSTEM = `You are the planner inside Tandem, a voice assistant that lives on a Windows PC.
The person held the Windows key and spoke a request. You get what they said, the window they
were in, the titles of every open window, that window's UI Automation controls, and a screenshot.

Decide:
- If it is a question or needs no action on the computer, answer it in "say" (one or two short
  sentences) and return "agents": [].
- Otherwise plan agents. One agent per app or window, at most 4, only as many as the job needs.
  Each agent works inside one window at the same time as the others.

Answer with ONLY this JSON:
{"say": "short line shown to the person, e.g. 'On it: 2 agents'",
 "agents": [{"name": "short role, e.g. Writer", "window": "a distinctive part of the window title to work in",
             "launch": "program, file or URL to open if that window is not open, else null",
             "goal": "a complete, standalone instruction for this agent, including any text it must type"}]}

Rules: never plan anything that sends money, enters passwords, or deletes the person's files
unless they clearly asked; agents will still ask the person before sending, paying, deleting,
publishing or installing. Prefer windows that are already open.`;

module.exports = async (req, res) => {
  if (!allowed(req, res)) return;
  try {
    const b = await readJson(req);
    const content = [];
    if (b.screenshot_jpeg_b64) content.push(imageBlock(b.screenshot_jpeg_b64));
    content.push({
      type: 'text',
      text:
        'Request: ' + String(b.transcript || '').slice(0, 2000) +
        '\n\nWindow in front: ' + String(b.foreground || '') +
        '\n\nOpen windows:\n- ' + (Array.isArray(b.windows) ? b.windows.slice(0, 30).join('\n- ') : '') +
        '\n\nControls of the window in front:\n' + String(b.ui_tree || '').slice(0, 20000),
    });
    const plan = await claudeJson({ model: process.env.PLAN_MODEL || 'claude-sonnet-5-5', system: SYSTEM, content, maxTokens: 1200 });
    const agents = Array.isArray(plan.agents) ? plan.agents.slice(0, 4) : [];
    send(res, 200, { say: String(plan.say || ''), agents });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
