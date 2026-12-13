// Draws the buddy cursor by your mouse, each agent's cursor and the gradient glow around the
// app it is working in. Everything here is display only: clicks pass straight through.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const layer = document.getElementById('layer');
  const buddy = document.getElementById('buddy');
  const cursors = {};
  const wins = {};
  const esc = (s) => String(s || '').replace(/[&<>"]/g, (ch) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[ch]));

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
    bubble.className = 'show ' + (s === 'error' ? 'err' : '');
    if (!timer) timer = setInterval(tick, 14);
  });
  T.event.listen('pill', (e) => {
    // The pill at the top already shows that it's listening, so the cursor stays plain then.
    const st = e.payload.state;
    buddy.dataset.state = st === 'listening' ? 'idle' : st;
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
  });

  const WORDS = { working: 'Working in ', waiting: 'Waiting for you in ', done: 'Finished in ', failed: 'Stopped in ', show: '' };
  const ICONS = {
    working: '<span class="mk g"><i></i><i></i><i></i></span>',
    waiting: '<svg viewBox="0 0 16 16"><path d="M6 3.5v9M10 3.5v9"/></svg>',
    done: '<svg viewBox="0 0 16 16"><path d="M3 8.5l3.2 3.2L13 4.8"/></svg>',
    failed: '<svg viewBox="0 0 16 16"><path d="M4 4l8 8M12 4l-8 8"/></svg>',
    show: '<svg viewBox="0 0 16 16"><path d="M3 3l9 4-4 1.5L6.5 13z"/></svg>',
  };
  // "Untitled - Notepad" reads better as "Notepad".
  const appName = (title) => String(title || '').split(/ [-–—|] /).pop().trim() || 'your app';

  T.event.listen('agentwin', (e) => {
    const w = e.payload;
    let el = wins[w.id];
    if (!el) {
      el = document.createElement('div');
      el.innerHTML = '<div class="halo"><i></i></div><div class="rim"></div><div class="chip"><span class="state"></span><span class="what"></span></div>';
      theme(el, w.color);
      layer.insertBefore(el, layer.firstChild);
      wins[w.id] = el;
    }
    const on = el.classList.contains('on') ? ' on' : '';
    el.className = 'win ' + w.status + (w.y < 58 ? ' inside' : '') + on;
    el.style.left = w.x + 'px';
    el.style.top = w.y + 'px';
    el.style.width = w.w + 'px';
    el.style.height = w.h + 'px';
    // Wait for the app to finish opening: the glow only appears once the window has kept the
    // same position and size for a moment, so it always matches the window it surrounds.
    const key = [w.x, w.y, w.w, w.h].join(',');
    if (el.dataset.rect !== key) {
      el.dataset.rect = key;
      if (!el.classList.contains('on')) {
        clearTimeout(el._settle);
        el._settle = setTimeout(() => {
          if (wins[w.id] === el && el.dataset.rect === key && w.w > 60 && w.h > 60) el.classList.add('on');
        }, 700);
      }
    }
    const app = appName(w.app);
    el.querySelector('.what').innerHTML = esc((WORDS[w.status] || '') + app);
    if (el.dataset.status !== w.status) {
      el.dataset.status = w.status;
      el.querySelector('.state').innerHTML = ICONS[w.status] || '';
    }
  });
  // Fade everything out instead of blinking it away.
  T.event.listen('clear', () => {
    for (const k of Object.keys(wins)) {
      const el = wins[k];
      clearTimeout(el._settle);
      el.classList.remove('on');
      setTimeout(() => el.remove(), 950);
      delete wins[k];
    }
    for (const k of Object.keys(cursors)) {
      const { m, t } = cursors[k];
      clearTimeout(t);
      movers.delete(m);
      m.el.remove();
      delete cursors[k];
    }
  });
})();
