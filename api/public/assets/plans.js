class Component extends DCLogic {
  constructor(p) { super(p); this.state = { yearly: false, px: 0, py: 0, blink: false, mood: p.reason === 'limit' ? 'sleepy' : 'happy' }; }

  componentDidMount() {
    this.reduce = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    this.onMove = (e) => this.setState({ px: e.clientX, py: e.clientY });
    window.addEventListener('pointermove', this.onMove);
    this.bt = setInterval(() => { this.setState({ blink: true }); setTimeout(() => this.setState({ blink: false }), 140); }, 3600);
  }
  componentWillUnmount() { window.removeEventListener('pointermove', this.onMove); clearInterval(this.bt); clearTimeout(this.t); }
  mascot() {
    const st = this.state, el = document.getElementById('sRemy');
    let ex = 0, ey = 0;
    if (el) {
      const r = el.getBoundingClientRect(), cx = r.left + r.width / 2, cy = r.top + r.height / 2;
      const dx = st.px - cx, dy = st.py - cy, len = Math.max(1, Math.hypot(dx, dy));
      if (st.px || st.py) { ex = dx / len * Math.min(len / 8, 16); ey = dy / len * Math.min(len / 8, 22); }
    }
    const mood = st.mood;
    let lid = { look: 0, happy: 8, surprised: 0, sleepy: 62 }[mood] || 0; if (st.blink) lid = 120;
    const mouths = { look: 'M160 236 L196 236 L196 228 L224 228 L224 236 L262 236', happy: 'M150 220 L170 220 L170 238 L250 238 L250 220 L270 220', surprised: 'M194 222 L226 222 L226 254 L194 254 Z', sleepy: 'M176 238 L244 238' };
    const brow = { look: 0, happy: -6, surprised: -14, sleepy: 8 }[mood] || 0;
    const big = true;
    return { cls: this.reduce ? '' : 'bob', w: big ? 182 : 140, h: big ? 130 : 100, ex: ex.toFixed(1), ey: ey.toFixed(1), lid, lowY: mood === 'happy' ? 172 : 300,
      mouth: mouths[mood] || mouths.look,
      browL: 'translate(0 ' + brow + ') rotate(' + (mood === 'happy' ? -4 : 0) + ' 135 74)', browR: 'translate(0 ' + brow + ') rotate(' + (mood === 'happy' ? 4 : 0) + ' 285 70)' };
  }
  renderVals() {
    const st = this.state, limit = this.props.reason === 'limit', y = st.yearly, ym = this.props.yearlyPerMonth ?? 13, mo = 16;
    const now = new Date(), mid = new Date(now); mid.setHours(24, 0, 0, 0); const mins = Math.round((mid - now) / 60000);
    return {
      m: this.mascot(), isLimit: limit,
      title: limit ? 'That\u2019s today\u2019s free Remy.' : 'Pick your power.',
      subtitle: limit ? 'Remy\u2019s resting until midnight. Or keep going right now with God.' : 'Start free. Upgrade when Remy is doing more of your day than you are.',
      reset: Math.floor(mins / 60) + 'h ' + (mins % 60) + 'm',
      tYear: y ? 'on' : '', tMonth: y ? '' : 'on', yearly: () => this.setState({ yearly: true }), monthly: () => this.setState({ yearly: false }),
      save: Math.round((1 - ym / mo) * 100),
      godPrice: y ? ym : mo, godBill: y ? 'Billed $' + (ym * 12) + ' once a year' : 'Billed monthly',
      mortalCta: limit ? 'Wait for tomorrow' : 'Keep using Mortal'
    };
  }
}
TandemDC.mount(Component, {"reason": "upgrade", "yearlyPerMonth": 13});
