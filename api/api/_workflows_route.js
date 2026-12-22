// POST {op: list | seen | save | delete | match, ...} : saved workflows (see _workflows.js).
'use strict';
const { allowed, readJson, send } = require('./_lib');
const wf = require('./_workflows');

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    const b = await readJson(req);
    switch (b.op) {
      case 'list':
        return send(res, 200, { workflows: (await wf.list(true)).map(wf.toHover) });
      case 'seen':
        return send(res, 200, await wf.seen(b));
      case 'save':
        return send(res, 200, await wf.save(b));
      case 'delete':
        return send(res, 200, await wf.remove(b.name));
      case 'match': {
        const w = await wf.match(b.text);
        return send(res, 200, { workflow: w ? { name: w.title, request: w.request, app: w.app, steps: w.steps || [] } : null });
      }
      default:
        return send(res, 400, { error: 'unknown op' });
    }
  } catch (e) {
    return send(res, 500, { error: String((e && e.message) || e).slice(0, 300) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
