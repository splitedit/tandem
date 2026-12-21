class Component extends DCLogic {
  constructor(p) {
    super(p);
    this.state = { del: 'ask', pos: { a: {x:0,y:0}, c: {x:0,y:0}, d: {x:0,y:0} }, stage: 0, px: 720, py: 300, mood: 'look', blink: false, look: 0, W: 1440, H: 900 };
    this.last = 0; this.moved = Date.now(); this.lastMove = null;
  }
  componentDidMount() {
    this.live = window.innerHeight < 2000;
    this.reduce = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    this.size = () => this.setState({ W: window.innerWidth || 1440, H: Math.min(window.innerHeight || 900, 1000) });
    this.size();
    this.onWheel = (e) => {
      if (!this.live || this.state.stage >= 3) return;
      e.preventDefault();
      const now = Date.now();
      if (Math.abs(e.deltaY) < 4 || now - this.last < 750) return;
      this.last = now; this.next();
    };
    this.ty = null;
    this.onTouchStart = (e) => { this.ty = e.touches[0].clientY; };
    this.onTouchMove = (e) => { if (this.live && this.state.stage < 3) e.preventDefault(); };
    this.onTouchEnd = (e) => {
      if (!this.live || this.state.stage >= 3 || this.ty === null) return;
      const dy = this.ty - (e.changedTouches[0] || {}).clientY; this.ty = null;
      if (Math.abs(dy) > 30) this.next();
    };
    this.onMove = (e) => {
      const now = Date.now(), lm = this.lastMove;
      let mood = this.state.mood;
      if (this.state.stage >= 3) {
        const p = this.place(3), cx = p.x + 210 * p.s, cy = p.y + 150 * p.s;
        const fast = lm && (Math.hypot(e.clientX - lm.x, e.clientY - lm.y) / Math.max(1, now - lm.t)) > 3;
        const near = Math.hypot(e.clientX - cx, e.clientY - cy) < 190;
        if (fast) { mood = 'surprised'; this.surpriseUntil = now + 1200; }
        else if (!(this.surpriseUntil > now)) mood = near ? 'happy' : 'look';
      }
      this.lastMove = { x: e.clientX, y: e.clientY, t: now }; this.moved = now;
      this.setState({ px: e.clientX, py: e.clientY, mood });
    };
    window.addEventListener('wheel', this.onWheel, { passive: false });
    window.addEventListener('touchstart', this.onTouchStart, { passive: true });
    window.addEventListener('touchmove', this.onTouchMove, { passive: false });
    window.addEventListener('touchend', this.onTouchEnd);
    window.addEventListener('pointermove', this.onMove);
    window.addEventListener('resize', this.size);
    // On the real site people also scroll with keys, the scrollbar or a menu link: dock Remy then.
    this.onScroll = () => { if (this.state.stage < 3 && window.scrollY > 40) this.setState({ stage: 3, mood: 'look' }); };
    window.addEventListener('scroll', this.onScroll, { passive: true });
    if (location.hash || window.scrollY > 40) this.setState({ stage: 3 });
    // Where the page can't scroll (a tall preview), play the intro by itself, then dock Remy.
    if (!this.live && !this.reduce) this.auto = [1500, 4200, 7000].map((t) => setTimeout(() => this.next(), t));
    if (!this.reduce) {
      this.timer = setInterval(() => {
        const st = this.state, now = Date.now(), ch = {};
        if (st.stage >= 3 && now - this.moved > 4000 && st.mood !== 'sleepy') ch.mood = 'sleepy';
        if (Math.random() < 0.22) { ch.blink = true; setTimeout(() => this.setState({ blink: false }), 140); }
        if (st.stage === 1 || st.stage === 2) ch.look = (st.look + 1) % 4;
        if (Object.keys(ch).length) this.setState(ch);
      }, 800);
    }
  }
  componentWillUnmount() {
    window.removeEventListener('wheel', this.onWheel); window.removeEventListener('touchstart', this.onTouchStart);
    window.removeEventListener('touchmove', this.onTouchMove); window.removeEventListener('touchend', this.onTouchEnd);
    window.removeEventListener('pointermove', this.onMove); window.removeEventListener('resize', this.size);
    clearInterval(this.timer);
  }
  next() { this.setState({ stage: Math.min(3, this.state.stage + 1), mood: this.state.stage + 1 === 1 ? 'happy' : 'look' }); }
  place(stage) {
    const W = this.state.W, H = this.state.H;
    if (stage === 1 || stage === 2) { const s = Math.min(W / 420, H / 300) * 0.72; return { s, x: (W - 420 * s) / 2, y: (H - 300 * s) / 2 + 90, r: stage === 1 ? -2 : 2 }; }
    if (stage >= 3) { const s = W < 640 ? 0.24 : 0.34; return { s, x: 22, y: H - 300 * s - 22, r: -4 }; }
    const s0 = Math.min(1, (W - 32) / 420); return { s: s0, x: (W - 420 * s0) / 2, y: H - 290 * s0, r: -4 };
  }
  drag(id) {
    return (e) => {
      if (e.button !== undefined && e.button !== 0) return;
      const sx = e.clientX, sy = e.clientY, p0 = this.state.pos[id];
      const move = (ev) => { this.setState({ pos: Object.assign({}, this.state.pos, { [id]: { x: p0.x + ev.clientX - sx, y: p0.y + ev.clientY - sy } }) }); };
      const up = () => { window.removeEventListener('pointermove', move); window.removeEventListener('pointerup', up); };
      window.addEventListener('pointermove', move); window.addEventListener('pointerup', up);
    };
  }
  renderVals() {
    const st = this.state, p = this.place(st.stage), take = st.stage === 1 || st.stage === 2;
    let ex, ey;
    if (take) { const L = [[-14, 0], [14, -8], [0, 18], [12, 12]][st.look]; ex = L[0]; ey = L[1]; }
    else {
      const cx = p.x + 210 * p.s, cy = p.y + 150 * p.s, dx = st.px - cx, dy = st.py - cy, len = Math.max(1, Math.hypot(dx, dy));
      ex = dx / len * Math.min(len / 10, 16); ey = dy / len * Math.min(len / 10, 22);
    }
    const mood = st.mood;
    let lid = { look: 0, happy: 8, surprised: 0, sleepy: 62 }[mood] || 0;
    if (st.blink) lid = 120;
    const low = mood === 'happy' ? 44 : 120;
    const mouths = {
      look: 'M160 236 L196 236 L196 228 L224 228 L224 236 L262 236',
      happy: 'M150 220 L170 220 L170 238 L250 238 L250 220 L270 220',
      surprised: 'M194 222 L226 222 L226 254 L194 254 Z',
      sleepy: 'M176 238 L244 238'
    };
    const brow = { look: [0, 0], happy: [-6, -6], surprised: [-14, -14], sleepy: [8, 8] }[mood] || [0, 0];
    return {
      a: st.pos.a, c: st.pos.c, d: st.pos.d,
      dragA: this.drag('a'), dragC: this.drag('c'), dragD: this.drag('d'),
      look: () => {},
      skip: () => this.setState({ stage: 3, mood: 'look' }),
      delAsk: st.del === 'ask', delDone: st.del === 'yes', delSkip: st.del === 'no',
      delYes: () => this.setState({ del: 'yes' }), delNo: () => this.setState({ del: 'no' }), delReset: () => this.setState({ del: 'ask' }),
      m: {
        tf: 'translate(' + p.x.toFixed(1) + 'px,' + p.y.toFixed(1) + 'px) rotate(' + p.r + 'deg) scale(' + p.s.toFixed(3) + ')',
        tr: this.reduce ? 'none' : 'transform .9s cubic-bezier(.2,.9,.2,1)',
        cls: take && !this.reduce ? 'wob' : (st.stage >= 3 && !this.reduce ? 'bob' : ''),
        takeover: take, s1: st.stage === 1, s2: st.stage === 2,
        ov: take ? 0.96 : 0, pe: take ? 'auto' : 'none', hideOv: take ? 'false' : 'true',
        ex: ex.toFixed(1), ex2: ex.toFixed(1), ey: ey.toFixed(1),
        lid: lid, lowY: low === 120 ? 300 : 172, lowY2: low === 120 ? 300 : 168,
        mouth: mouths[mood] || mouths.look,
        browL: 'translate(0 ' + brow[0] + ') rotate(' + (mood === 'happy' ? -4 : 0) + ' 135 74)',
        browR: 'translate(0 ' + brow[1] + ') rotate(' + (mood === 'happy' ? 4 : 0) + ' 285 70)'
      }
    };
  }
}
TandemDC.mount(Component, {});
