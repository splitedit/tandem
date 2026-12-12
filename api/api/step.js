// POST {agent, goal, window_title, ui_tree, history, screenshot_jpeg_b64?} -> one action.
// Called once per agent step, so it uses the fast cheap model and a cached system prompt.
'use strict';
const { allowed, readJson, send, claudeJson, imageBlock, pickModel, noDash } = require('./_lib');

const SYSTEM = `You are one agent inside Tandem, working inside a single Windows app for the person.
You see the app's UI Automation controls as lines: [id] Role "Name" value="..." @x,y WxH.
Pick exactly ONE next action toward the goal. Answer with ONLY this JSON:
{"kind": "invoke|type|key|focus|look|wait|done|ask|fail",
 "id": number or null, "text": string or null, "keys": string or null,
 "label": "3-5 words shown by your cursor, e.g. 'typing the title'",
 "risky": true/false, "question": string or null}

- invoke: press the control [id] (buttons, menu items, tabs, checkboxes, list items).
- type: put "text" into the field [id] (replaces what is there).
- key: press "keys" like "ctrl+s", "enter", "ctrl+a"; give "id" to focus a control first.
- focus: focus [id]. look: ask for a screenshot next step when the controls are not enough.
- wait: something is loading. done: the goal is complete. fail: impossible, put why in "text".
- ask: you need the person (missing info, a choice only they can make): put it in "question".
Set "risky": true, with a clear "question", for anything that sends, submits, posts, publishes,
pays, buys, deletes, installs, or closes unsaved work. Never type passwords or card numbers: ask.
Look at "history": don't repeat an action that FAILED the same way; try another route.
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
        'You are: ' + String(b.agent || 'Agent') +
        '\nGoal: ' + String(b.goal || '').slice(0, 3000) +
        '\nWindow: ' + String(b.window_title || '') +
        '\n\nWhat you did so far:\n' + (Array.isArray(b.history) && b.history.length ? b.history.slice(-24).join('\n') : '(nothing yet)') +
        '\n\nControls now:\n' + String(b.ui_tree || '').slice(0, 10000),
    });
    const a = await claudeJson({ model: pickModel('step'), system: SYSTEM, content, maxTokens: 250 });
    const id = Number.isInteger(a.id) ? a.id : null;
    send(res, 200, {
      kind: String(a.kind || 'fail'),
      id,
      text: a.text == null ? null : noDash(a.text),
      keys: a.keys == null ? null : String(a.keys),
      label: noDash(a.label),
      risky: a.risky === true,
      question: a.question == null ? null : noDash(a.question),
    });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};
