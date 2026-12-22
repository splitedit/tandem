// Shared by Tandem's user-app pages (user.html, remy.html, review.html): talking to the app, and Remy's face.
// The pages talk to Tandem through one command, `control` (app/src-tauri/src/hover.rs), and hear its
// "desk" events. Plain script (no build step), so it loads straight from app/ui.
(function () {
  'use strict';
  const T = window.__TAURI__;
  const label = (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.metadata && window.__TAURI_INTERNALS__.metadata.currentWindow && window.__TAURI_INTERNALS__.metadata.currentWindow.label) || 'preview';

  function call(op, data) {
    if (!T) return Promise.reject(new Error('Tandem is not running'));
    return T.core.invoke('control', { op, data: data || {} });
  }
  function invoke(cmd, args) {
    if (!T) return Promise.reject(new Error('Tandem is not running'));
    return T.core.invoke(cmd, args || {});
  }
  const handlers = {};
  function on(kind, fn) {
    (handlers[kind] = handlers[kind] || []).push(fn);
  }
  if (T) {
    T.event.listen('desk', (e) => {
      const p = e.payload || {};
      (handlers[p.kind] || []).forEach((fn) => {
        try { fn(p.payload || {}); } catch (err) { console.error(err); }
      });
      (handlers['*'] || []).forEach((fn) => fn(p.kind, p.payload || {}));
    }, { target: label });
  }

  // ---- Remy's face (from the design: a stone block with two orange eyes that follow the mouse) ----
  const MOUTHS = {
    look: 'M160 236 L196 236 L196 228 L224 228 L224 236 L262 236',
    happy: 'M150 220 L170 220 L170 238 L250 238 L250 220 L270 220',
    surprised: 'M194 222 L226 222 L226 254 L194 254 Z',
    sleepy: 'M176 238 L244 238',
  };
  let faceSeq = 0;
  const faces = [];
  const reduce = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  function face(el, opts) {
    opts = opts || {};
    const id = 'rf' + (++faceSeq);
    const w = opts.width || 112, h = opts.height || Math.round(w * 300 / 420);
    el.innerHTML = '<svg class="remy-face' + (reduce || opts.still ? '' : ' bob') + '" width="' + w + '" height="' + h + '" viewBox="0 0 420 300" style="overflow:visible' + (opts.shadow === false ? '' : ';filter:drop-shadow(0 16px 22px rgba(0,0,0,.5))') + '" aria-hidden="true">' +
      '<defs><clipPath id="' + id + 'L"><ellipse cx="138" cy="150" rx="40" ry="58"/></clipPath><clipPath id="' + id + 'R"><ellipse cx="282" cy="146" rx="40" ry="58"/></clipPath></defs>' +
      '<polygon points="0,6 420,0 414,300 6,294" fill="#2A292A"/><polygon points="0,6 420,0 386,30 34,36" fill="#4B494B"/><polygon points="0,6 34,36 40,262 6,294" fill="#3A383A"/><polygon points="420,0 414,300 380,264 386,30" fill="#262526"/><polygon points="6,294 40,262 380,264 414,300" fill="#1C1B1C"/><polygon points="34,36 386,30 380,264 40,262" fill="#353335"/>' +
      '<g stroke="#4E4C4E" stroke-width="2" stroke-linecap="round" fill="none"><path d="M70 60 l22 -6 M330 52 l26 10 M60 230 l18 4 M352 236 l-20 8 M210 58 l14 2"/></g>' +
      '<g class="bl"><polygon points="92,70 176,62 178,74 150,77 148,82 94,84" fill="#1E1D1E"/></g>' +
      '<g class="br"><polygon points="242,58 328,64 326,78 272,74 270,79 244,72" fill="#1E1D1E"/></g>' +
      '<ellipse cx="138" cy="150" rx="46" ry="64" fill="#1E1D1E"/><ellipse cx="282" cy="146" rx="46" ry="64" fill="#1E1D1E"/>' +
      '<g clip-path="url(#' + id + 'L)"><ellipse cx="138" cy="150" rx="40" ry="58" fill="#E2703F"/><path class="pu" d="M126 128 L126 168 L136 158 L143 174 L150 171 L143 155 L156 155 Z" fill="#1E1D1E"/><rect class="lid" x="90" y="88" width="100" height="0" fill="#2A292A"/><rect class="low" x="90" y="300" width="100" height="60" fill="#2A292A"/></g>' +
      '<g clip-path="url(#' + id + 'R)"><ellipse cx="282" cy="146" rx="40" ry="58" fill="#E2703F"/><path class="pu" d="M270 124 L270 164 L280 154 L287 170 L294 167 L287 151 L300 151 Z" fill="#1E1D1E"/><rect class="lid" x="234" y="84" width="100" height="0" fill="#2A292A"/><rect class="low" x="234" y="300" width="100" height="60" fill="#2A292A"/></g>' +
      '<path class="mouth" d="' + MOUTHS.look + '" fill="none" stroke="#1E1D1E" stroke-width="12" stroke-linejoin="miter" stroke-linecap="square"/>' +
      '</svg>';
    const f = { el, svg: el.firstChild, mood: opts.mood || 'look', blink: false };
    faces.push(f);
    paint(f);
    return {
      set(mood) { f.mood = mood; paint(f); },
    };
  }

  let px = 0, py = 0;
  function paint(f) {
    const svg = f.svg; if (!svg || !svg.isConnected) return;
    let ex = 0, ey = 0;
    if (px || py) {
      const r = svg.getBoundingClientRect(), cx = r.left + r.width / 2, cy = r.top + r.height / 2;
      const dx = px - cx, dy = py - cy, len = Math.max(1, Math.hypot(dx, dy));
      ex = dx / len * Math.min(len / 8, 16); ey = dy / len * Math.min(len / 8, 22);
    }
    const mood = f.mood;
    let lid = { look: 0, happy: 8, surprised: 0, sleepy: 62 }[mood] || 0;
    if (f.blink) lid = 120;
    const brow = { look: 0, happy: -6, surprised: -14, sleepy: 8 }[mood] || 0;
    svg.querySelectorAll('.pu').forEach((p) => p.setAttribute('transform', 'translate(' + ex.toFixed(1) + ' ' + ey.toFixed(1) + ')'));
    svg.querySelectorAll('.lid').forEach((r) => r.setAttribute('height', lid));
    svg.querySelectorAll('.low').forEach((r) => r.setAttribute('y', mood === 'happy' ? 172 : 300));
    svg.querySelector('.mouth').setAttribute('d', MOUTHS[mood] || MOUTHS.look);
    svg.querySelector('.bl').setAttribute('transform', 'translate(0 ' + brow + ') rotate(' + (mood === 'happy' ? -4 : 0) + ' 135 74)');
    svg.querySelector('.br').setAttribute('transform', 'translate(0 ' + brow + ') rotate(' + (mood === 'happy' ? 4 : 0) + ' 285 70)');
  }
  window.addEventListener('pointermove', (e) => { px = e.clientX; py = e.clientY; faces.forEach(paint); });
  if (!reduce) {
    setInterval(() => {
      faces.forEach((f) => { f.blink = true; paint(f); });
      setTimeout(() => faces.forEach((f) => { f.blink = false; paint(f); }), 140);
    }, 3800);
  }

  // ---- small helpers ----
  const ICON = {
    mic: '<svg width="16" height="16" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true"><path d="M3 0h2v5H3zM1 3h1v2h1v1h2V5h1V3h1v2H6v1H5v1H3V6H2V5H1z" fill="currentColor"/></svg>',
    keys: '<svg width="16" height="16" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true"><path d="M0 1h8v6H0zM1 2v4h6V2zM2 3h1v1H2zM4 3h1v1H4zM6 3h1v1H6zM3 5h2v1H3z" fill="currentColor"/></svg>',
    agents: '<svg width="16" height="16" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true"><path d="M0 0h1v5h1V4h1v1h1v1h1v1H3V6H2v1H1v1H0zM5 2h3v3H5z" fill="currentColor"/></svg>',
    saved: '<svg width="16" height="16" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true"><path d="M1 0h6v8L4 6 1 8z" fill="currentColor"/></svg>',
    panel: '<svg width="16" height="16" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true"><path d="M0 0h8v8H0zM1 1v6h3V1zM5 1v6h2V1z" fill="currentColor"/></svg>',
    stop: '<svg width="14" height="14" viewBox="0 0 8 8" shape-rendering="crispEdges" aria-hidden="true"><path d="M1 1h6v6H1z" fill="currentColor"/></svg>',
    google: '<svg width="20" height="20" viewBox="0 0 48 48" aria-hidden="true"><path fill="#EA4335" d="M24 9.5c3.54 0 6.71 1.22 9.21 3.6l6.85-6.85C35.9 2.38 30.47 0 24 0 14.62 0 6.51 5.38 2.56 13.22l7.98 6.19C12.43 13.72 17.74 9.5 24 9.5z"/><path fill="#4285F4" d="M46.98 24.55c0-1.57-.15-3.09-.38-4.55H24v9.02h12.94c-.58 2.96-2.26 5.48-4.78 7.18l7.73 6c4.51-4.18 7.09-10.36 7.09-17.65z"/><path fill="#FBBC05" d="M10.53 28.59c-.48-1.45-.76-2.99-.76-4.59s.27-3.14.76-4.59l-7.98-6.19C.92 16.46 0 20.12 0 24c0 3.88.92 7.54 2.56 10.78l7.97-6.19z"/><path fill="#34A853" d="M24 48c6.48 0 11.93-2.13 15.89-5.81l-7.73-6c-2.15 1.45-4.92 2.3-8.16 2.3-6.26 0-11.57-4.22-13.47-9.91l-7.98 6.19C6.51 42.62 14.62 48 24 48z"/></svg>',
  };
  const WAVE = '<span class="wave" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span>';
  function esc(s) {
    return String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  }
  // "66% left today": the server counts what Remy's work costs against the plan's daily budget,
  // and this shows what is still left (the bar beside it empties the same way).
  function left(acc) {
    if (!acc || !acc.limit) return '';
    const pct = Math.max(0, Math.min(100, Math.round(100 * (1 - (acc.used || 0) / acc.limit))));
    return pct + '% left today';
  }
  function planName(acc) {
    const p = (acc && acc.plan) || 'mortal';
    return { mortal: 'Mortal', god: 'God', celestial: 'Celestials', celestials: 'Celestials', admin: 'Admin' }[p] || (p.charAt(0).toUpperCase() + p.slice(1));
  }
  function ago(iso) {
    const t = Date.parse(iso); if (!t) return '';
    const s = Math.max(0, (Date.now() - t) / 1000);
    if (s < 60) return 'just now';
    if (s < 3600) return Math.round(s / 60) + ' min ago';
    if (s < 86400) return Math.round(s / 3600) + ' h ago';
    return Math.round(s / 86400) + ' d ago';
  }

  window.TDM = { label, call, invoke, on, face, ICON, WAVE, esc, left, planName, ago, inApp: !!T };
})();
