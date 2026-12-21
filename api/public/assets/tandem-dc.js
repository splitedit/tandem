/* Tandem site runtime.
 * The pages were designed as live components: markup with {{ holes }}, if-blocks and a
 * `class Component` that holds the state. This file runs that same component on the real
 * site: it fills the holes, shows and hides the if-blocks and wires the events, and
 * re-renders (in place, without rebuilding the page) whenever the component calls setState.
 * It also fills [PLACEHOLDERS] from Vercel environment variables (SITE_*) via /api/site-config.
 */
(function () {
  'use strict';
  var HOLE = /\{\{\s*([^}]+?)\s*\}\}/g;
  var comp = null, vals = {}, queued = false, bindings = null, cfg = {};

  function lookup(path) {
    path = String(path).trim();
    if (path === 'true') return true;
    if (path === 'false') return false;
    if (/^-?\d+(\.\d+)?$/.test(path)) return Number(path);
    var parts = path.split('.'), o = vals;
    for (var i = 0; i < parts.length; i++) { if (o == null) return undefined; o = o[parts[i]]; }
    return o;
  }
  function fill(tpl) {
    return tpl.replace(HOLE, function (_, p) { var v = lookup(p); return v == null ? '' : String(v); });
  }

  function DCLogic(props) { this.props = props || {}; this.state = {}; }
  DCLogic.prototype.setState = function (u, cb) {
    var next = typeof u === 'function' ? u(this.state, this.props) : u;
    this.state = Object.assign({}, this.state, next || {});
    schedule();
    if (cb) setTimeout(cb, 0);
  };
  DCLogic.prototype.forceUpdate = function () { schedule(); };
  window.DCLogic = DCLogic;

  function collect(root) {
    var b = { text: [], attrs: [], ifs: [], events: [] };
    root.querySelectorAll('[data-t]').forEach(function (el) { b.text.push(el); });
    root.querySelectorAll('dc-if').forEach(function (el) { b.ifs.push(el); });
    root.querySelectorAll('*').forEach(function (el) {
      for (var i = 0; i < el.attributes.length; i++) {
        var a = el.attributes[i];
        if (a.name.indexOf('data-tpl-') === 0) b.attrs.push({ el: el, name: a.name.slice(9), tpl: a.value });
        if (a.name.indexOf('data-on-') === 0) b.events.push({ el: el, type: a.name.slice(8), path: a.value });
      }
    });
    b.events.forEach(function (ev) {
      ev.el.addEventListener(ev.type, function (e) {
        var fn = lookup(ev.path);
        if (typeof fn === 'function') fn(e);
        else if (ev.type === 'submit') e.preventDefault();
      });
    });
    return b;
  }

  function render() {
    queued = false;
    if (!comp) return;
    vals = comp.renderVals() || {};
    bindings.text.forEach(function (el) {
      var v = lookup(el.getAttribute('data-t')); v = v == null ? '' : String(v);
      if (el.textContent !== v) el.textContent = v;
    });
    bindings.attrs.forEach(function (a) {
      var v = fill(a.tpl);
      if (a.name === 'value') { if (a.el.value !== v) a.el.value = v; return; }
      if (a.el.getAttribute(a.name) !== v) a.el.setAttribute(a.name, v);
    });
    bindings.ifs.forEach(function (el) {
      var on = !!lookup(el.getAttribute('data-if'));
      if (el.hidden === on) el.hidden = !on;
    });
    applyCfg(document);
  }
  function schedule() {
    if (queued || !bindings) return;
    queued = true;
    (window.requestAnimationFrame || setTimeout)(render);
  }

  /* ---------- [PLACEHOLDER] config from Vercel ---------- */
  var BR = /\[([A-Z0-9][A-Z0-9 _'.,/-]*)\]/g;
  function key(label) { return label.trim().replace(/[^A-Z0-9]+/g, '_').replace(/^_|_$/g, ''); }
  function sub(str) {
    return str.replace(BR, function (m, label) { var v = cfg[key(label)]; return v ? v : m; });
  }
  function applyCfg(root) {
    if (!Object.keys(cfg).length) return;
    root.querySelectorAll('[data-cfg]').forEach(function (el) {
      var v = cfg[el.getAttribute('data-cfg')];
      // "-" hides the placeholder (for notes like [REMOVE ONCE THE INSTALLER IS SIGNED]).
      if (v === '-') { el.textContent = ''; el.hidden = true; }
      else if (v && el.textContent !== v) el.textContent = v;
    });
    root.querySelectorAll('[data-cfgtpl-href]').forEach(function (el) {
      var v = sub(el.getAttribute('data-cfgtpl-href'));
      if (!BR.test(v)) el.setAttribute('href', v);
      BR.lastIndex = 0;
    });
  }
  function setCfg(extra) { Object.assign(cfg, extra || {}); applyCfg(document); }

  function mount(Component, defaults) {
    // Long pages load their lower half as a second file; put it in place first.
    var inc = document.querySelectorAll('[data-include]');
    if (inc.length) {
      Promise.all(Array.prototype.map.call(inc, function (el) {
        return fetch(el.getAttribute('data-include')).then(function (r) { return r.text(); }).then(function (html) {
          el.insertAdjacentHTML('beforebegin', html); el.remove();
        });
      })).then(function () {
        start(Component, defaults);
        if (location.hash) { var t = document.getElementById(location.hash.slice(1)); if (t) t.scrollIntoView(); }
      });
      return;
    }
    start(Component, defaults);
  }

  function start(Component, defaults) {
    var props = Object.assign({}, defaults || {});
    try {
      var q = new URLSearchParams(location.search);
      q.forEach(function (v, k) { if (k in props) props[k] = /^\d+$/.test(v) ? Number(v) : (v === 'true' ? true : v === 'false' ? false : v); });
    } catch (e) {}
    bindings = collect(document.body);
    comp = new Component(props);
    if (!comp.state) comp.state = {};
    render();
    if (comp.componentDidMount) comp.componentDidMount();
    window.addEventListener('pagehide', function () { if (comp && comp.componentWillUnmount) comp.componentWillUnmount(); });
  }

  window.TandemDC = { mount: mount, setCfg: setCfg, cfg: cfg, schedule: schedule };

  fetch('/api/site-config', { headers: { accept: 'application/json' } })
    .then(function (r) { return r.ok ? r.json() : {}; })
    .then(function (j) { setCfg(j); window.dispatchEvent(new CustomEvent('tandem-config', { detail: cfg })); })
    .catch(function () {});
})();
