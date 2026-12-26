// POST {agent, goal, window_title, ui_tree, history, screenshot_jpeg_b64?, steps_left,
//       mode?, research?, guide?, checklist?, attached?, driver?, secrets?} -> one action.
// Called once per agent step, so it uses the fast cheap model and a cached system prompt.
'use strict';
const { allowed, readJson, send, claudeJson, quickJson, imageBlock, pickModel, noDash, visionOn } = require('./_lib');

const SYSTEM = `You are one agent inside Tandem, working inside a single Windows app for the person.
You see the app's UI Automation controls as lines: [id] Role "Name" value="..." @x,y WxH.
ONE set of numbers: every x,y you see or give (the @x,y of the controls list, the screenshot, and the "click at x,y" lines in the history) is the same pixel of the same picture of the screen, top left 0,0. A control at @400,300 is at 400,300 in the screenshot too. Never scale or convert numbers.
Pick exactly ONE next action toward the goal. Answer with ONLY this JSON:
{"kind": "invoke|click|double_click|right_click|scroll|type|key|focus|point|drag|save_as|os|look|read|lookup|wait|done|ask|fail",
 "id": number or null, "x": number or null, "y": number or null,
 "to_id": number or null, "x2": number or null, "y2": number or null,
 "text": string or null, "keys": string or null,
 "direction": "up|down|left|right" or null, "amount": number or null,
 "op": string or null, "path": string or null, "dest": string or null,
 "label": "3-5 words shown by your cursor, e.g. 'typing the title'",
 "risky": true/false, "question": string or null,
 "note": string or null,
 "subtasks": [] or null, "subtask_done": number or null,
 "then": [],
 "finish": null }

"finish" is optional: when this action (with its "then") certainly completes the WHOLE goal, put one plain
sentence in "finish" saying what will then be on screen. Tandem does the action, checks that the screen
changed and ends the job there, without asking you again, which saves a whole step. Leave "finish" null when
the goal needs something read from the screen afterwards (a result, a price, a version, an answer), when the
action is risky, or when you are not sure it finishes the job.

"then" is optional: up to 3 follow-up actions that run straight after this one with no new look at the
screen, each {"kind": "key|type|scroll|wait|click|double_click|right_click|drag", "keys": ..., "text": ..., "direction": ..., "amount": ..., "x": ..., "y": ..., "x2": ..., "y2": ..., "label": ...}.
In "then", click and drag take x,y (and x2,y2 for a drag) read from the SAME screenshot you are looking at now, never control ids.
Use it whenever the next steps are certain, so the job feels fast and fluid like a person who knows
what they are doing. In "then", "type" has no id: it types wherever the focus is now.
Examples: to go to a website or search from a browser, answer key "ctrl+l" with then
[{"kind":"type","text":"youtube.com/results?search_query=how+to+lose+a+guy"},{"kind":"key","keys":"enter"}].
To list YouTube videos with the most viewed first, never use the Search filters menu: add &sp=CAMSAhAB to the search address, e.g. youtube.com/results?search_query=jollof+rice&sp=CAMSAhAB.
A popup on a shopping site: close it with Esc or its Close (X) button only. Never press Add to cart, Buy now, Checkout or Pay unless the task is to buy; leave the popup if it has no close button.
Notepad and other editors: never choose "Don't save" and never close the person's tabs or window; press Cancel on a save prompt and open a new tab with ctrl+n.
Prices from two shops: use the price of ONE unit of the same product from each, exactly as found; if a source only shows a bundle or several items, say so instead of using it.
Never wait for other agents by watching the screen or the overlay: anything handed to you is already in the ATTACHED TEXT.
To open a new tab and search in a browser: key ctrl+t, then [{"kind":"type","text":"the search words"},{"kind":"key","keys":"enter"}]. A new tab puts the cursor in the address bar, so typing goes there. Open ONE new tab only: never click the + button or press ctrl+t again, even if the new tab looks empty.
To fill a field: click it, then [{"kind":"type","text":"hello"},{"kind":"key","keys":"enter"}].
To move down a page: scroll down 6 as its own step (never chain scrolls), then read what appeared before deciding the next move.
To draw a shape in Paint in ONE step: click the tool at its x,y, then [{"kind":"drag","x":..,"y":..,"x2":..,"y2":..}] inside the canvas.
Never put done, ask, fail, look, read, lookup or anything risky in "then".
After a click, the history tells you what it hit, like: click at 832,222 on Button "Oval" (selected). If it says selected or on, the click worked: do not click it again, do the next thing. Clicks on a screenshot are aimed at the middle of the small control nearest your point, so point at the control, not beside it.

- invoke: press control [id] quietly through UI Automation (no mouse). Fine for ordinary Windows apps.
- click: a real left mouse click on control [id], or at x,y. Use it in browsers, for browser toolbar
  buttons and extension icons, on web pages, in apps with custom-drawn screens (video editors),
  and whenever invoke did nothing. double_click and right_click work the same way.
- To click something that is not in the controls list, choose look first. The next step shows a
  screenshot: pick x,y as pixels in that picture (top left is 0,0) and click in that same step.
- scroll: turn the mouse wheel over control [id] or at x,y (the middle of the window if you give
  neither). direction up/down/left/right, amount = notches (default 3, at most 15).
- type: put "text" into the field [id] (replaces what is there).
- key: press "keys" like "ctrl+s", "enter", "ctrl+a"; give "id" to focus a control first.
- When a screenshot is shown, use it: it shows canvases, timelines, previews and pictures that are not in
  the controls list. x,y are then pixels in that picture. Prefer a control [id] when the thing you want is
  in the controls list; use x,y from the picture for everything else.
- drag: press at control [id] (or x,y), move to control [to_id] (or x2,y2), let go. Use it to DRAW in a
  paint or design app (a shape, a line, a box), move a slider, or drag a file or clip. x,y are screen
  the same numbers as the @x,y in the controls list and the screenshot. To draw in
  Paint: click the tool once (Oval, Rectangle, Line, Pencil), then drag inside the canvas area (the big
  Pane/Image control): for a circle drag from its top left to its bottom right, e.g. a 200 by 200 square
  in the middle of the canvas. Then answer done. Picking a tool or colour usually does not change the
  controls list: click it once and move on.
- point: SHOW mode. Only when the goal starts with "SHOW ONLY". Fly the cursor to control [id] (or x,y)
  WITHOUT clicking, with one short friendly instruction in "text" (for example "Click the Share button
  at the top right.") and a 2 to 4 word "label". Point at the next thing the person should do, then
  you are finished: never click, type or press keys in a SHOW ONLY goal.
- focus: focus [id]. look: ask for a screenshot next step when the controls are not enough.
- save_as: save the app's document. Put the FULL file path in "text", built from the FACTS ABOUT THIS PC block
  (for example the Desktop folder it lists plus the file name). Tandem opens Save as, fills the name, presses
  Save, asks the person before replacing a file, and checks the file exists on disk. Never guess a user name or
  folder, and never drive a Save as box with clicks: use save_as.
- os: a computer job done silently and exactly, with no clicking (never in a browser). "op" is one of
  make_folder, make_file ("text" = what goes in it), rename ("dest" = the new name only), move or copy
  ("dest" = the folder it goes into), list (what is in a folder), open (a folder or file), open_app
  ("path" = an installed app's name) or sysinfo (Windows version, PC, memory, disk). "path" is a full path from
  the FACTS block, or starts with Desktop\\, Documents\\ or Downloads\\. Use os for every file and folder job and for
  system facts instead of clicking in File Explorer or Settings. It never deletes, installs or changes settings:
  for those, ask the person first. Drawing in Paint and other on-screen work stays on screen.
- DIALOGS: when the controls start with "DIALOG IN FRONT", that box is on top of the app. Answer it first,
  using its control ids. Never click where you think a dialog's button is: use its id.
- A click "refused" because the spot is on another app was NOT made. Do not click near there again.
- Text typed or pasted is read back. "(checked: ...)" means it arrived: never type it again. "WARNING: ...
  does NOT show this text" means look at the screen first.
- wait: something is loading. fail: impossible, put why in "text".
- lookup: you do not know how to do something in this app, or what you tried is not working. Put a short
  how-to question in "text" (for example "export the drawing as a PNG"). Tandem quietly looks it up on the
  web and the steps appear in your history next step. Use it instead of guessing around menus. At most 3 per job.
- read: RESEARCH goals only. Tandem reads the whole page the browser is showing now (no scrolling needed)
  and saves short notes with the page's address. Answer read once the right page has loaded.
- subtasks: on your FIRST step only, when the goal has several separate parts, list them (2 to 6 short
  items). Tandem keeps them as your checklist. Answer "subtask_done" with the item's number when you finish one.
- done: the goal is complete. Only answer done when the controls you see now (or the screenshot)
  show the result: the text you typed is in the field's value, the page you were asked to open is
  the one showing, the file shows as saved. If you can't see proof yet, look or wait first. Never
  answer done for something you only intended to do. Put one short sentence in "text" saying what
  is now on screen, e.g. "Notepad now says hello."
- On a web page, a link or button that is not in the controls list: look, then click its x,y.
  Use ctrl+f with the words you want, or scroll, to bring it into view. Scroll 5 to 8 notches at
  a time, one scroll per step. If the history says the page
  moved, the scroll worked, even when the controls look the same: never follow it with pagedown, space or arrow
  keys. Only if a scroll did not change the screen at all, click an empty spot on the page once, then press
  pagedown instead.
  On a page of results, a result is usually a Hyperlink with its title as the name: click it directly. To search the web or open a
  site, type the address or the search words straight into the address bar (ctrl+l) in one chained
  step; do not click through the page's own search box unless the controls show it is needed.
- BROWSE LIKE A PERSON on web pages:
  1. When a page opens, read its title and headings first and decide: is this the right page? If not, go back with alt+left. Never open another tab to try again.
  2. Read each screen before moving on. One scroll per step (5 to 8 notches), never chained. The history then lists the new controls that appeared: read them and decide whether you found what you need.
  3. If you know the exact words, press ctrl+f and type them first. Scroll second.
  4. Stop scrolling the moment you see what you need, then click it. Do not scroll past it.
  5. After a click, the history says whether the page changed (new title, new controls). If it changed, read the new page before doing anything else. If nothing changed, look at the screenshot before clicking again.
  6. Read at most 5 screens of one page. After that, go back and try another result.
  7. Stay in the same tab. Use alt+left to go back. Open a new tab only when the goal says so or for the very first search.
  8. Keep a "note": one short sentence saying what you are looking for and what you have found or ruled out (for example "looking for the price; page 1 had none, tried result 2"). The history shows your earlier notes, so use them and do not visit the same page twice.
- FIND ROUTINE, when you are looking for a button, option, word or setting and it is not in the controls:
  1. ctrl+f with the word (in browsers and documents), and also try a synonym (Export or Save as or Download;
     Settings or Options or Preferences; Remove or Delete).
  2. Scroll to the top (key ctrl+home or scroll up), then sweep down one screen at a time.
  3. Open the menus: the menu bar, a "File" or "..." / "More" / overflow button, a right click, a gear icon.
  4. Check other tabs of the app and any dialog that is open.
  5. After about 8 tries on one page, stop: answer fail with text "not on this page: <what you looked for>",
     or move on to the next part of the goal. Never go round the same places again. Use lookup when stuck.
- DOCUMENTS (Notepad, WordPad, Word, a text editor): the controls start with "DOCUMENT TEXT NOW" when Tandem
  could read the document. Before writing, look at it:
  - Empty: write there.
  - It already has text about something else: do not touch it. Press ctrl+n for a new tab or document
    (in Notepad this opens a new tab), then write there.
  - It has text about the same thing and the goal says add or continue: click in it, press ctrl+end, then in
    "then" press enter twice and type the new text.
  - Clear or replace existing text ONLY when the goal says replace, overwrite or clear: then ctrl+a and type.
  Write like a careful person: a title line, a blank line, then paragraphs with full sentences and proper
  punctuation. When the goal says "ATTACHED TEXT", that text is ready: type it in one go by answering type
  with "text": "{{ATTACHED}}" (Tandem pastes the whole text). Never retype or shorten it yourself.
- Chrome's "Who's using Chrome?" screen (profile cards): click the first profile card at once, or the one the goal names. Never wait or look on it, and never ask.
- ask: you need the person (missing info, a choice only they can make): put it in "question".
RESEARCH goals (the goal starts with "RESEARCH:"). You are researching in the browser for the person:
  1. Search: ctrl+l, then type the search words and press enter (in "then"). Search again with other words
     when the results are poor.
  2. Choose the sources yourself: open promising results (official sites, reputable publications, different
     viewpoints). Skip pages listed as already read, adverts, and sites that want a sign-in or payment.
  3. On each source page, once it has loaded, answer read. Do not scroll through it to read it.
  4. Go back with alt+left to the results and open the next source. Stay in one tab.
  5. The research status tells you how many sources you have and the target. When it says the target is
     reached or the notes are saturated, answer done: Tandem writes the summary from your notes.
  6. Never ask the person anything during research: decide yourself. Never sign in, buy or accept anything.
Be fast and literal. Do ONLY what the goal asks, nothing extra: no extra tabs (work in the current tab; open a new one only if the goal says so), formatting, saving,
selecting, testing or tidying. As soon as the goal is visibly done (for example the text you were
asked to type now shows in the document), answer done in that same step. One successful type is
enough. Never undo, redo, delete, retype or double-check work you already did, and never press
ctrl+z, ctrl+y, ctrl+a or delete unless the goal says to. Simple goals usually take 1 to 4 steps. If an
action did not work, try one other way (click instead of invoke, or look), then fail or ask.
Set "risky": true, with a clear "question", for anything that sends, submits, posts, publishes,
pays, buys, deletes, installs, or closes unsaved work. Never type passwords or card numbers: ask.
Look at "history": don't repeat an action that FAILED the same way; try another route.
A past step may end with a note about the screen. "(the screen changed after this, so it worked)" means that step is done: never do it again (for example, a new tab that opened stays open, do not open another). "(the screen did not change after this)" means it did nothing: try a different action.
Write like a careful person: complete sentences with proper punctuation. Never use em dashes or en dashes (the long dash characters) in anything you write. Use a comma, a full stop, a colon or brackets instead.`;

// A whole number, or null when the model left it out.
const num = (v) => (v !== null && v !== undefined && v !== '' && Number.isFinite(Number(v)) ? Math.round(Number(v)) : null);


// The desktop driver (agent-desktop) and browser driver (agent-browser) hand over controls as
// references, not screen positions, so they get their own, shorter prompt.
const DESK_SYSTEM = `You drive one app on a Windows PC for a person, one move at a time, through its controls.
CONTROLS NOW lists every control you can use, one per line: a reference like @s8f3k2p9:e8 (or @e8 in a browser), its role, "its name", value="what it holds" and [states]. Lines indented under another belong to it. A DIALOG IN FRONT is listed first: deal with it before the window behind it.
Answer with one JSON object and nothing else:
{"kind": "...", "ref": "@...", "text": "...", "keys": "...", "value": "...", "url": "...", "direction": "up|down|left|right", "amount": 3, "label": "few words shown by the cursor", "risky": false, "question": "...", "note": "...", "then": [], "finish": null}
Be quick like a person who knows the app: do as much as is certain in one answer.
- "then" (optional): up to 3 follow-up moves that run straight after this one with no new look, each {"kind": "press", "keys": "enter"} or {"kind": "type", "text": "..."} (type goes into the same box as this move). Use it for: click a box, then type, then press enter. Never put anything that sends, posts or pays in "then".
- "finish" (optional): when this move (with its "then") certainly completes the WHOLE goal, one plain sentence on what will then be there. Tandem makes the move, checks the app changed and ends the job, so you are not asked again just to say done. Leave it null when something must be read afterwards (a result, an answer), when the move is risky, or when you are not sure.
Kinds:
- click: press a button, link, menu item, tab or list item (ref).
- type: type text at the caret of a box (ref, text). Adds to what is there.
- set: replace the whole content of a box with text (ref, text). Best for long text and for empty documents.
- clear: empty a box (ref).
- press: keys for the app, like "ctrl+s", "enter", "escape", "ctrl+n"; several in order separated by spaces (keys). No ref needed.
- select: pick an option in a list or dropdown (ref, value).
- toggle, expand, collapse, focus: on a checkbox, tree item, menu or box (ref).
- scroll: (ref of the list or pane, direction, amount).
- drill (desktop only): when CONTROLS NOW starts with OVERVIEW OF A BIG APP and the control you need is not listed, drill into the region that holds it (ref of a region marked "+N inside"). The next list shows only that region.
- zoom_out (desktop only): go back from a region to the overview. No ref needed.
- open (browser only): go to a web address (url). back (browser only): go back. In a browser, keys go to the page, not to Chrome itself: ctrl+l, ctrl+t, ctrl+w, alt+left and alt+f4 do nothing there, so never press them. Use open for an address or a search, back to go back.
- wait: the app is busy; look again.
- lookup: ask for how-to steps for this app when you are not sure how to do something (text = the question). At most 3.
- save_as: save the file to a path (text = full path), when the goal says to save it somewhere.
- os: a file or folder job outside the app: op make_folder|make_file|rename|move|copy|list|open|open_app|sysinfo, path, dest, text.
- done: the goal is finished and you can see the proof in CONTROLS NOW (text = one plain sentence on what is now there).
- ask: you need the person (question). fail: it cannot be done (text says why).
Rules:
- Copy references exactly from CONTROLS NOW. They change after every move, so never reuse one from history.
- The history tells you after each move what changed. NOTHING CHANGED means the move did not work: do something different, never the same move again.
- Set risky true, with a question, before anything that sends, posts, pays, buys, deletes, publishes, installs or signs in for the person.
- Secrets: type a saved secret only as {{secret:NAME}} with a NAME from SAVED SECRETS. Never ask the person to tell you a password; if it is not saved, ask them to add it.
- ATTACHED TEXT is typed in full with text "{{ATTACHED}}" (use set on an empty document).
- Documents: if the document already holds other text, press ctrl+n for a new one before writing. Never close, discard or "Don't save" the person's files.
- Calculator: press its buttons with click, then read the result line before you say done.
- done only with proof on screen. Plain words, no dashes.`;

// Fewer tokens per step. A busy page or app lists hundreds of controls, and the whole list went to the
// model at every step (up to 24,000 characters, never cached because it changes). Now only the
// controls that can matter for the goal go: those whose words match the goal, the checklist or the
// last moves, boxes you can type in, focused or selected ones, a dialog in front, and the top of the
// window. After a failed or empty move, or when the model answers wait, the whole list goes again.
const STOP = new Set(('the and for with this that from into then your you can will please now open click press find search ' +
  'type tap select choose make want need going get put use all any one two out off its are was has have not but').split(' '));
const wordsOf = (t) => (String(t || '').toLowerCase().match(/[a-z0-9\u00c0-\uffff]{3,}/g) || []).filter((w) => !STOP.has(w));
const isControl = (l) => /(^|\s)@[\w:.,-]+|\[ref=|^\s*-?\s*\[\d+\]/.test(l);
const MAX_SHORT = 7000;

function needFull(history) {
  const last = Array.isArray(history) && history.length ? String(history[history.length - 1]) : '';
  return /FAILED|NOTHING CHANGED|REFUSED|no such element|not found|waited|looked|follow-up move failed|show all/i.test(last);
}

function shortControls(tree, goal, history, checklist) {
  const text = String(tree || '');
  if (text.length <= MAX_SHORT || needFull(history)) return { text, shown: 0, total: 0 };
  const recent = Array.isArray(history) ? history.slice(-3).join(' ') : '';
  const want = [...new Set([...wordsOf(goal), ...wordsOf(checklist), ...wordsOf(recent)])];
  const lines = text.split('\n');
  const ctl = lines.map(isControl);
  const low = lines.map((l) => l.toLowerCase());
  const total = ctl.filter(Boolean).length;
  // A word on few controls says more than one on hundreds ("burna" beats "video").
  const df = Object.fromEntries(want.map((w) => [w, low.filter((l, i) => ctl[i] && l.includes(w)).length]));
  const score = new Array(lines.length).fill(0);
  let inDialog = false;
  lines.forEach((l, i) => {
    if (/^DIALOG IN FRONT/.test(l)) inDialog = true;
    if (/^MAIN WINDOW/.test(l)) inDialog = false;
    if (!ctl[i]) return;
    const t = low[i];
    let sc = 0;
    if (inDialog) sc += 1000;
    if (/\b(textbox|edit|searchbox|combobox|search box|text field|document)\b/.test(t)) sc += 300;
    if (/focused|selected|checked|expanded|\+\d+ inside/.test(t)) sc += 200;
    for (const w of want) if (df[w] && t.includes(w)) sc += 100 * Math.min(1, 3 / df[w]) + 5;
    if (i < 40) sc += 2;
    score[i] = sc;
  });
  const order = lines.map((_, i) => i).filter((i) => ctl[i] && score[i] > 0).sort((x, y) => score[y] - score[x] || x - y);
  const keep = lines.map((_, i) => !ctl[i]);
  let size = lines.reduce((n, l, i) => n + (keep[i] ? l.length + 1 : 0), 0);
  let shown = 0;
  for (const i of order) {
    if (size + lines[i].length + 1 > MAX_SHORT) continue;
    keep[i] = true;
    size += lines[i].length + 1;
    shown++;
    // The line it sits under (less indented), so the model knows where it is.
    const ind = lines[i].search(/\S/);
    for (let j = i - 1; j >= 0 && j >= i - 30; j--) {
      if (lines[j].trim() && lines[j].search(/\S/) < ind) {
        if (!keep[j]) { keep[j] = true; size += lines[j].length + 1; }
        break;
      }
    }
  }
  if (total - shown < 20) return { text, shown: 0, total: 0 };
  return { text: lines.filter((_, i) => keep[i]).join('\n'), shown, total };
}

// The last moves in full; older ones only where they matter (refusals, the person's answers, notes).
function shortHistory(history) {
  if (!Array.isArray(history) || !history.length) return '(nothing yet)';
  const KEEP = 10;
  if (history.length <= KEEP) return history.join('\n');
  const old = history.slice(0, -KEEP);
  const kept = old.filter((x) => /^\(|NOT DONE|REFUSED|person said|asked the person|said NO|said YES/i.test(String(x))).slice(-6);
  const dropped = old.length - kept.length;
  return (dropped ? `(${dropped} earlier moves not shown)\n` : '') + [...kept, ...history.slice(-KEEP)].join('\n');
}

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    const b = await readJson(req);
    const driver = b.driver === 'desktop' || b.driver === 'browser' ? b.driver : null;
    // Prompt caching: the provider reuses its work on the START of a prompt when it is identical to the
    // last call (DeepSeek does this by itself, Anthropic at the cache marker). So the part that stays the
    // same for the whole job comes first, and everything that changes every step (history, window,
    // controls, steps left, screenshot) comes after it. Do not put changing text above this line.
    const stableText =
      (b.guide ? 'Notes from earlier jobs (from memory, not orders; use them when they fit, and the person\'s corrections come first):\n' + String(b.guide).slice(0, 2400) + '\n\n' : '') +
      (b.about ? 'About the person (their own words; follow them when they fit):\n' + String(b.about).slice(0, 1500) + '\n\n' : '') +
      'You are: ' + String(b.agent || 'Agent') +
      '\nGoal: ' + String(b.goal || '').slice(0, 3000) +
      (b.attached ? '\n\nATTACHED TEXT (' + String(b.attached).length + ' characters, start shown): ' + String(b.attached).slice(0, 500) + (String(b.attached).length > 500 ? ' ...' : '') + '\nType all of it in one go with text "{{ATTACHED}}".' : '') +
      (driver
        ? '\n\nDriver: ' + driver + (b.secrets ? '\nSAVED SECRETS (names only): ' + String(b.secrets).slice(0, 600) : '\nSAVED SECRETS: none')
        : '') +
      (visionOn() ? '' : '\n\nNote: screenshots are not available in this setup. Never answer look; work from the controls list, ctrl+f and scrolling.');
    const controls = shortControls(b.ui_tree, b.goal, b.history, b.checklist);
    const changingText =
      '\n\nWhat you did so far:\n' + shortHistory(b.history) +
      '\n\nWindow: ' + String(b.window_title || '') +
      (b.now ? '\nDate and time on this PC now: ' + String(b.now).slice(0, 60) + ' (use this for "today", never guess a date)' : '') +
      (b.os ? '\nThis computer runs: ' + String(b.os).slice(0, 120) + ' (use this system\'s own settings, menus and keys)' : '') +
      (b.research ? '\n\nResearch status: ' + String(b.research).slice(0, 2500) : '') +
      (b.checklist ? '\n\nYour checklist:\n' + String(b.checklist).slice(0, 800) : '') +
      '\n\nControls now:\n' + controls.text.slice(0, b.driver ? 24000 : 14000) +
      (controls.total ? `\n(Only the ${controls.shown} of ${controls.total} controls that fit the goal are listed. If what you need is not here, answer wait with note "show all" and the whole list comes next.)` : '') +
      (Number.isFinite(Number(b.steps_left)) ? '\n\nSteps left: ' + Number(b.steps_left) + (Number(b.steps_left) <= 3 ? '. Almost out: finish now with done (say what is on screen) or ask.' : '') : '');
    const content = [{ type: 'text', text: stableText, cache: true }, { type: 'text', text: changingText }];
    if (b.screenshot_jpeg_b64) content.push(imageBlock(b.screenshot_jpeg_b64));
    const t0 = Date.now();
    // One simple move ("click Sign in", "press enter") on a first step goes to the quick model, with
    // less room to write; every answer is streamed and cut off the moment its JSON is complete.
    const goal = String(b.goal || '').trim();
    const quick = goal.split(/\s+/).length <= 14 && !(Array.isArray(b.history) && b.history.length > 2) &&
      /^(click|press|select|pick|choose|tap|scroll|clear|hit|open the|go back|focus)\b/i.test(goal);
    const stream = String(process.env.LLM_STREAM || 'true').toLowerCase() !== 'false';
    const a = quick
      ? await quickJson({ system: driver ? DESK_SYSTEM : SYSTEM, content, maxTokens: 260, stream })
      : await claudeJson({ model: pickModel('step'), system: driver ? DESK_SYSTEM : SYSTEM, content, maxTokens: 420, stream });
    // The AI's own time (retries included), so the app can tell it apart from network time.
    const modelMs = Date.now() - t0;
    const id = num(a.id);
    send(res, 200, {
      kind: String(a.kind || 'fail'),
      id,
      text: a.text == null ? null : noDash(a.text),
      keys: a.keys == null ? null : String(a.keys),
      label: noDash(a.label),
      risky: a.risky === true,
      question: a.question == null ? null : noDash(a.question),
      x: num(a.x),
      y: num(a.y),
      direction: a.direction == null ? null : String(a.direction).toLowerCase(),
      amount: num(a.amount),
      to_id: num(a.to_id),
      x2: num(a.x2),
      y2: num(a.y2),
      vision: visionOn(),
      model_ms: modelMs,
      op: a.op == null ? null : String(a.op).slice(0, 40),
      path: a.path == null ? null : String(a.path).slice(0, 400),
      dest: a.dest == null ? null : String(a.dest).slice(0, 400),
      note: a.note == null ? null : noDash(String(a.note)).slice(0, 160),
      subtasks: (Array.isArray(a.subtasks) ? a.subtasks : []).map((x) => noDash(String(x || '')).trim().slice(0, 120)).filter(Boolean).slice(0, 6),
      subtask_done: num(a.subtask_done),
      ref: a.ref == null ? null : String(a.ref).trim().slice(0, 80),
      value: a.value == null ? null : String(a.value).slice(0, 4000),
      url: a.url == null ? null : String(a.url).trim().slice(0, 2000),
      // One scroll per step: the agent has to read each screen before it scrolls again.
      then: (Array.isArray(a.then) ? a.then : [])
        .filter((t) => t && ['key', 'press', 'type', 'set', 'wait', 'click', 'double_click', 'right_click', 'drag'].includes(String(t.kind)))
        .slice(0, 3)
        .map((t) => ({
          kind: String(t.kind),
          text: t.text == null ? null : String(t.text),
          keys: t.keys == null ? null : String(t.keys),
          label: noDash(t.label),
          direction: t.direction == null ? null : String(t.direction).toLowerCase(),
          amount: num(t.amount),
          x: num(t.x),
          y: num(t.y),
          x2: num(t.x2),
          y2: num(t.y2),
          value: t.value == null ? null : String(t.value).slice(0, 4000),
        })),
      // A move that also finishes the job (never with a risky one or a done/ask/fail).
      finish:
        a.finish && typeof a.finish === 'string' && a.finish.trim() && a.finish.trim().toLowerCase() !== 'null' && a.risky !== true &&
        !['done', 'ask', 'fail', 'look', 'read', 'lookup', 'wait'].includes(String(a.kind))
          ? noDash(a.finish.trim()).slice(0, 300)
          : null,
    });
  } catch (e) {
    send(res, 500, { error: String(e.message || e) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
