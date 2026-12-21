// Draws the buddy cursor by your mouse and each agent's cursor. Everything here is display only: clicks pass straight through.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const layer = document.getElementById('layer');
  const buddy = document.getElementById('buddy');
  const cursors = {};

  // Each agent colour sent by the app maps to a three-stop gradient.
  const THEMES = {
    '#3b82f6': ['#22d3ee', '#6d6bff', '#e879f9'],
    '#a855f7': ['#a855f7', '#ec4899', '#818cf8'],
    '#f97316': ['#fb923c', '#f43f5e', '#fbbf24'],
    '#22c55e': ['#34d399', '#06b6d4', '#a3e635'],
    '#ec4899': ['#f472b6', '#a855f7', '#fb7185'],
    '#eab308': ['#fbbf24', '#f97316', '#fde68a'],
  };
  const theme = (el, color) => {
    const [a, b, c] = THEMES[color] || [color, color, color];
    el.style.setProperty('--a', a);
    el.style.setProperty('--b', b);
    el.style.setProperty('--c', c);
    el.style.setProperty('--glow', a + '55');
    el.style.setProperty('--shade', b + '55');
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
    // A long reply or an error sits in the bottom-right corner instead, so it never covers the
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
    bubble.className = 'show ' + (s === 'error' ? 'err' : '') + (s === 'error' || target.length > 140 ? ' dock' : '');
    if (!timer) timer = setInterval(tick, 14);
  });
  T.event.listen('pill', (e) => {
    // The pill already shows that it's listening, so the cursor stays plain then.
    const st = e.payload.state;
    buddy.dataset.state = st === 'listening' ? 'idle' : st;
    // While the AI plans, the label says what Tandem is about to do ("Opening Chrome").
    if (st === 'thinking') {
      const lab = document.querySelector('#think .shim');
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
      el.innerHTML = '<svg viewBox="0 0 24 24"><defs><linearGradient id="g' + c.id + '" x1="0" y1="0" x2="1" y2="1"><stop offset="0" style="stop-color:var(--a)"/><stop offset="1" style="stop-color:var(--b)"/></linearGradient></defs><path d="M4.6 3.2 19.3 10.4q1.3.8-.1 1.4l-5.9 1.9-2.7 5.8q-.8 1.3-1.4-.1L3.3 4.5q-.3-1.7 1.3-1.3z" fill="url(#g' + c.id + ')" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg><span class="tag"></span>';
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
