// Draws the buddy cursor by your mouse and each agent's cursor. Everything here is display only: clicks pass straight through.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const layer = document.getElementById('layer');
  const buddy = document.getElementById('buddy');
  const cursors = {};
  // The pixel hand (design file: User app, agent cursors), filled with the agent's colour.
  const HAND = '<svg class="hand" viewBox="0 0 15 18" shape-rendering="crispEdges"><path d="M4 1h2v1h-2zM4 2h2v1h-2zM4 3h2v1h-2zM4 4h2v1h-2zM4 5h2v1h-2zM7 5h2v1h-2zM4 6h2v1h-2zM7 6h2v1h-2zM10 6h2v1h-2zM4 7h2v1h-2zM7 7h2v1h-2zM10 7h2v1h-2zM13 7h1v1h-1zM1 8h2v1h-2zM4 8h10v1h-10zM1 9h13v1h-13zM2 10h12v1h-12zM3 11h11v1h-11zM3 12h10v1h-10zM4 13h9v1h-9zM4 14h8v1h-8zM5 15h7v1h-7zM5 16h7v1h-7z" fill="var(--a)"/><path d="M4 0h2v1h-2zM3 1h1v1h-1zM6 1h1v1h-1zM3 2h1v1h-1zM6 2h1v1h-1zM3 3h1v1h-1zM6 3h1v1h-1zM3 4h1v1h-1zM6 4h3v1h-3zM3 5h1v1h-1zM6 5h1v1h-1zM9 5h3v1h-3zM3 6h1v1h-1zM6 6h1v1h-1zM9 6h1v1h-1zM12 6h2v1h-2zM1 7h3v1h-3zM6 7h1v1h-1zM9 7h1v1h-1zM12 7h1v1h-1zM14 7h1v1h-1zM0 8h1v1h-1zM3 8h1v1h-1zM14 8h1v1h-1zM0 9h1v1h-1zM14 9h1v1h-1zM1 10h1v1h-1zM14 10h1v1h-1zM2 11h1v1h-1zM14 11h1v1h-1zM2 12h1v1h-1zM13 12h1v1h-1zM3 13h1v1h-1zM13 13h1v1h-1zM3 14h1v1h-1zM12 14h1v1h-1zM4 15h1v1h-1zM12 15h1v1h-1zM4 16h1v1h-1zM12 16h1v1h-1zM4 17h9v1h-9z" fill="#111011"/></svg>';

  // Each agent colour sent by the app maps to one of the app's flat colours (Remy's palette).
  const PALETTE = {
    '#3b82f6': '#E2703F',
    '#a855f7': '#8FCB8F',
    '#f97316': '#E8D36A',
    '#22c55e': '#7FB3E6',
    '#ec4899': '#F08A5D',
    '#eab308': '#D8D4CE',
  };
  const theme = (el, color) => {
    el.style.setProperty('--a', PALETTE[color] || '#E2703F');
  };

  // Cursors move on springs, so they glide and settle instead of sliding in straight steps.
  const movers = new Set();
  let last = 0;
  const frame = (now) => {
    const dt = Math.min(0.032, (now - last) / 1000 || 0.016);
    last = now;
    for (const m of movers) {
      for (let i = 0; i < 4; i++) {
        m.vx += ((m.tx - m.x) * m.k - m.vx * m.d) * (dt / 4);
        m.vy += ((m.ty - m.y) * m.k - m.vy * m.d) * (dt / 4);
        m.x += m.vx * (dt / 4);
        m.y += m.vy * (dt / 4);
      }
      if (Math.abs(m.tx - m.x) + Math.abs(m.ty - m.y) < 0.3 && Math.abs(m.vx) + Math.abs(m.vy) < 4) {
        m.x = m.tx; m.y = m.ty; m.vx = m.vy = 0;
        movers.delete(m);
      }
      m.el.style.transform = 'translate(' + m.x + 'px,' + m.y + 'px)';
      // The arrow leans into the direction it is travelling.
      m.arrow.style.rotate = Math.max(-16, Math.min(16, m.vx * 0.012)) + 'deg';
    }
    if (movers.size) requestAnimationFrame(frame);
    else last = 0;
  };
  const moveTo = (m, x, y) => {
    m.tx = x; m.ty = y;
    if (!movers.size) requestAnimationFrame(frame);
    movers.add(m);
  };
  const mover = (el, x, y, k, d) => {
    el.style.transform = 'translate(' + x + 'px,' + y + 'px)';
    return { el, arrow: el.querySelector(':scope > svg'), x, y, tx: x, ty: y, vx: 0, vy: 0, k, d };
  };

  const bubble = document.getElementById('bubble');
  const me = mover(buddy, -100, -100, 900, 58);
  let shown = '', target = '', timer = null, hideT = null, seen = false;

  // Keeps the bubble on screen: flips to the left edge of the cursor or slides up when needed.
  const place = () => {
    const bx = me.tx, by = me.ty, w = bubble.offsetWidth, h = bubble.offsetHeight;
    // A long reply sits in the bottom-right corner instead, so it never covers the
    // page or app an agent is working in (or the one you are looking at).
    if (bubble.classList.contains('dock')) {
      bubble.style.left = window.innerWidth - 24 - w - bx + 'px';
      bubble.style.top = window.innerHeight - 96 - h - by + 'px';
      return;
    }
    bubble.style.left = bx + 26 + w > window.innerWidth - 8 ? -(w + 6) + 'px' : '26px';
    bubble.style.top = by + 18 + h > window.innerHeight - 8 ? Math.max(-by + 8, window.innerHeight - 8 - by - h) + 'px' : '18px';
  };
  const tx = bubble.querySelector('.tx');
  const render = () => {
    tx.textContent = shown;
    place();
  };
  const tick = () => {
    if (shown.length >= target.length) {
      clearInterval(timer);
      timer = null;
      render(false);
      hideT = setTimeout(() => bubble.classList.remove('show'), 4000 + target.length * 35);
      return;
    }
    const step = target.length - shown.length > 160 ? 5 : target.length - shown.length > 60 ? 2 : 1;
    shown = target.slice(0, shown.length + step);
    render(true);
  };

  T.event.listen('buddy', (e) => {
    const x = e.payload.x + 14, y = e.payload.y + 16;
    if (!seen) { seen = true; me.x = x; me.y = y; }
    moveTo(me, x, y);
    if (bubble.classList.contains('show')) place();
  });
  // Replies use plain punctuation: no em dashes, even if a model slips one in.
  const plain = (s) =>
    String(s || '')
      .replace(/^\s*—\s*/, '')
      .replace(/\s*—\s*/g, ', ')
      .replace(/\s+–\s+/g, ', ')
      .replace(/,\s*,/g, ',')
      .replace(/,\s*([.!?;:])/g, '$1');

  T.event.listen('say', (e) => {
    const s = e.payload.state;
    // The bubble only ever shows Tandem's reply, never what you said.
    if (s === 'thinking' || s === 'listening') return;
    clearTimeout(hideT);
    target = plain(e.payload.text);
    if (!target.startsWith(shown)) shown = '';
    bubble.className = 'show ' + (s === 'error' ? 'err' : '') + (target.length > 140 ? ' dock' : '');
    if (!timer) timer = setInterval(tick, 14);
  });
  T.event.listen('pill', (e) => {
    // The notch already shows that Remy is listening, so the cursor stays plain then.
    const st = e.payload.state;
    buddy.dataset.state = st === 'listening' ? 'idle' : st;
    // While the AI plans, the label says what Tandem is about to do ("Opening Chrome").
    if (st === 'thinking') {
      const lab = document.querySelector('#think .lab');
      if (lab) lab.textContent = String(e.payload.text || '').trim() || 'Thinking';
    }
  });

  const ripple = (el) => {
    el.classList.add('press');
    setTimeout(() => el.classList.remove('press'), 520);
    const r = document.createElement('div');
    r.className = 'ripple';
    r.onanimationend = () => r.remove();
    el.appendChild(r);
  };
  T.event.listen('cursor', (e) => {
    const c = e.payload;
    let cur = cursors[c.id];
    if (!cur) {
      const el = document.createElement('div');
      el.className = 'cur agent';
      theme(el, c.color);
      el.innerHTML = HAND + '<span class="tag"></span>';
      layer.appendChild(el);
      cur = cursors[c.id] = { m: mover(el, c.x, c.y, 380, 33), label: '', t: null };
    }
    const tag = cur.m.el.querySelector('.tag');
    tag.textContent = c.label;
    moveTo(cur.m, c.x, c.y);
    if (c.label !== cur.label && c.label !== 'reading' && c.label !== 'done') {
      clearTimeout(cur.t);
      cur.t = setTimeout(() => ripple(cur.m.el), 230);
    }
    cur.label = c.label;
    // A finished agent's cursor leaves the screen: soon after "done" or "failed", and any cursor
    // that hasn't moved for a while (its agent stopped or was replaced), so the screen never fills up.
    clearTimeout(cur.gone);
    const finished = /^(done|failed|stopped|finished)\b/i.test(c.label || '');
    cur.gone = setTimeout(() => fade(c.id), finished ? 1400 : 12000);
  });

  const fade = (id) => {
    const cur = cursors[id];
    if (!cur) return;
    clearTimeout(cur.t);
    clearTimeout(cur.gone);
    delete cursors[id];
    const el = cur.m.el;
    el.style.transition = 'opacity .45s ease';
    el.style.opacity = '0';
    setTimeout(() => {
      movers.delete(cur.m);
      el.remove();
    }, 480);
  };
  T.event.listen('cursor_gone', (e) => fade(e.payload.id));

  // A soft click the moment a spoken command is understood, before anything is said back.
  let ctx = null;
  T.event.listen('tick', () => {
    try {
      ctx = ctx || new (window.AudioContext || window.webkitAudioContext)();
      if (ctx.state === 'suspended') ctx.resume();
      const t = ctx.currentTime, o = ctx.createOscillator(), g = ctx.createGain();
      o.type = 'sine';
      o.frequency.setValueAtTime(1200, t);
      o.frequency.exponentialRampToValueAtTime(700, t + 0.05);
      g.gain.setValueAtTime(0.0001, t);
      g.gain.exponentialRampToValueAtTime(0.12, t + 0.005);
      g.gain.exponentialRampToValueAtTime(0.0001, t + 0.07);
      o.connect(g).connect(ctx.destination);
      o.start(t);
      o.stop(t + 0.08);
    } catch (_) {}
  });

  // No glow is drawn around the app an agent works in: the person asked for it to go.

  // Fade everything out instead of blinking it away.
  T.event.listen('clear', () => {
    for (const k of Object.keys(cursors)) {
      const { m, t, gone } = cursors[k];
      clearTimeout(t);
      clearTimeout(gone);
      movers.delete(m);
      m.el.remove();
      delete cursors[k];
    }
  });
})();
