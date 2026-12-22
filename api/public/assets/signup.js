// Read before the sign-in library starts: it removes ?code= from the address once it has used it.
const CAME_BACK = /[?&#](code|access_token)=/.test(location.href);
class Component extends DCLogic {
  constructor(p) { super(p); this.state = { mode: p.mode === 'login' ? 'login' : 'signup', step: p.state || 'form', name: '', email: '', code: '', resent: false, px: 0, py: 0, blink: false, mood: 'look' }; }

  componentDidMount() {
    this.reduce = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    this.onMove = (e) => this.setState({ px: e.clientX, py: e.clientY });
    window.addEventListener('pointermove', this.onMove);
    window.addEventListener('tandem-config', () => this.boot()); this.bt = setInterval(() => { this.setState({ blink: true }); setTimeout(() => this.setState({ blink: false }), 140); }, 3600);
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

  sb() {
    if (this._sb) return this._sb;
    const c = TandemDC.cfg;
    if (!window.supabase || !c.SUPABASE_URL || !c.SUPABASE_ANON_KEY) return null;
    this._sb = window.supabase.createClient(c.SUPABASE_URL, c.SUPABASE_ANON_KEY, { auth: { detectSessionInUrl: true, persistSession: true, flowType: 'pkce' } });
    return this._sb;
  }
  notReady() { this.setState({ err: 'Sign-in is being set up. Try again in a few minutes.', mood: 'sleepy' }); }
  async sendCode(again) {
    const sb = this.sb(); if (!sb) return this.notReady();
    this.setState({ err: '', busy: true });
    const { error } = await sb.auth.signInWithOtp({ email: this.state.email.trim(), options: { shouldCreateUser: this.state.mode !== 'login', data: this.state.name.trim() ? { name: this.state.name.trim() } : undefined } });
    if (error) return this.setState({ err: error.message, busy: false, mood: 'surprised' });
    this.setState({ step: 'code', mood: 'look', resent: !!again, busy: false });
  }
  async verify(code) {
    const sb = this.sb(); if (!sb) return this.notReady();
    const { data, error } = await sb.auth.verifyOtp({ email: this.state.email.trim(), token: code, type: 'email' });
    if (error) return this.setState({ err: 'That code didn\u2019t work. Check the newest email, or send a new code.', mood: 'surprised' });
    this.signedIn(data && data.session);
  }
  async withGoogle() {
    const sb = this.sb(); if (!sb) return this.notReady();
    const { error } = await sb.auth.signInWithOAuth({ provider: 'google', options: { queryParams: { prompt: 'select_account' }, redirectTo: location.origin + '/signup?mode=' + this.state.mode + (this.device() ? '&device=' + encodeURIComponent(this.device()) : '') } });
    if (error) this.setState({ err: error.message, mood: 'surprised' });
  }
  signedIn(session) {
    const u = session && session.user;
    const name = (u && u.user_metadata && (u.user_metadata.name || u.user_metadata.full_name)) || this.state.name || (u && u.email ? u.email.split('@')[0] : '');
    this.setState({ step: 'done', mood: 'happy', name: String(name).split(' ')[0] });
    // Opened from the app (?device=...): hand this sign-in to the app, which is waiting for it.
    if (session && this.device()) this.handOff(session);
    setTimeout(() => this.fixOpen(), 0);
  }
  appLink() { return this.device() ? 'tandem://signed-in?device=' + encodeURIComponent(this.device()) : 'tandem://open'; }
  fixOpen() {
    document.querySelectorAll('.open a.btn').forEach((a) => { a.removeAttribute('data-cfgtpl-href'); a.href = this.appLink(); });
  }
  openApp() {
    this.fixOpen();
    try { window.location.href = this.appLink(); } catch (e) {}
  }
  device() {
    let d = '';
    try { d = new URLSearchParams(location.search).get('device') || ''; } catch (e) {}
    return /^[A-Za-z0-9_-]{32,128}$/.test(d) ? d : '';
  }
  async handOff(session) {
    this.setState({ handing: true });
    try {
      const r = await fetch('/api/handoff', { method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer ' + session.access_token },
        body: JSON.stringify({ device: this.device(), refresh_token: session.refresh_token }) });
      this.setState({ handing: false, handed: r.ok, err: r.ok ? '' : 'Tandem didn’t get your sign-in. Close this page and sign in from the app again.' });
      // Back to the app: the browser asks "Open Tandem?", and Tandem collects the sign-in at once.
      if (r.ok) this.openApp();
    } catch (e) { this.setState({ handing: false, err: 'Tandem didn’t get your sign-in. Check your connection and try again.' }); }
  }

  async boot() {
    const sb = this.sb(); if (!sb) return;
    const { data } = await sb.auth.getSession();
    // Back from Google (or an email code): hand the sign-in over. An older sign-in on this site is
    // not used by itself, so the app only opens once the person has actually signed in now.
    if (data && data.session && CAME_BACK) return this.signedIn(data.session);
    if (CAME_BACK) {
      // The session can land a moment later: take it when it does.
      sb.auth.onAuthStateChange((ev, session) => { if (session && this.state.step !== 'done') this.signedIn(session); });
      return;
    }
    // The app's "Continue with Google" opens this page with ?go=google: go straight to Google.
    else if (this.device() && new URLSearchParams(location.search).get('go') === 'google') this.withGoogle();
  }
  renderVals() {
    const st = this.state, login = st.mode === 'login';
    const ok = /.+@.+\..+/.test(st.email);
    return {
      m: this.mascot(), isLogin: login, isSignup: !login,
      leftSub: login ? 'Log in and Remy picks up where you left off, with your plan and everything it learned about your apps.' : 'Make a free account, open the app, and say "Remy". That\u2019s the whole setup.',
      st: { form: st.step === 'form', code: st.step === 'code', done: st.step === 'done' },
      winTitle: st.step === 'done' ? 'tandem · signed in' : (login ? 'tandem · log in' : 'tandem · sign up'),
      tabSign: login ? '' : 'on', tabLog: login ? 'on' : '',
      toSignup: () => this.setState({ mode: 'signup' }), toLogin: () => this.setState({ mode: 'login' }),
      setName: (e) => this.setState({ name: e.target.value }), setEmail: (e) => this.setState({ email: e.target.value }),
      sendCls: ok ? '' : 'off',
      submit: (e) => { if (e && e.preventDefault) e.preventDefault(); if (ok) this.sendCode(); },
      google: () => this.withGoogle(),
      emailShown: st.email || 'you@example.com', nameShown: st.name.trim() || this.props.demoName || 'there',
      setCode: (e) => { const v = e.target.value.replace(/\D/g, ''); this.setState({ code: v, err: '' }); if (v.length === 6) this.verify(v); },
      resend: () => this.sendCode(true), err: st.err || '', resendLabel: st.resent ? 'Sent again \u2713' : "Didn't get it? Send again",
      restart: () => this.setState({ step: 'form' }),
      doneSub: this.device() ? (st.handed ? 'You\u2019re signed in. Go back to Tandem: Remy is ready. You can close this page.' : (st.handing ? 'Sending your sign-in to Tandem\u2026' : 'Almost there\u2026')) : 'You\u2019re signed in. Open Tandem on your PC and sign in there to start.'
    };
  }
}
TandemDC.mount(Component, {"mode": "signup", "state": "form", "demoName": "Dean"});
