// Which installer this device needs: Windows, a Mac (Apple silicon or Intel), Linux or Android.
function detectOs() {
  const ua = navigator.userAgent || '';
  if (/android/i.test(ua)) return 'android';
  const p = ((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || ua).toLowerCase();
  if (p.includes('mac') && !/iphone|ipad/i.test(ua)) return 'mac-arm';
  if (p.includes('linux') && !/android/i.test(ua)) return 'linux';
  return 'windows';
}

// Browsers don't say which kind of Mac this is; the graphics chip's name does ("Apple M1", "Intel").
function macKind(done) {
  try {
    if (navigator.userAgentData && navigator.userAgentData.getHighEntropyValues) {
      navigator.userAgentData.getHighEntropyValues(['architecture']).then(v => done(v && v.architecture === 'x86' ? 'mac-intel' : 'mac-arm')).catch(() => done(null));
      return;
    }
    const gl = document.createElement('canvas').getContext('webgl');
    const ext = gl && gl.getExtension('WEBGL_debug_renderer_info');
    const r = ext ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) : '';
    done(/intel|amd|radeon/i.test(r) ? 'mac-intel' : null);
  } catch (e) { done(null); }
}

const OS = {
  windows: { name: 'Windows', note: 'For Windows 10 and 11', file: 'tandem-setup.exe', done: 'It\u2019s in your Downloads folder. Open it to install Tandem.' },
  'mac-arm': { name: 'Mac', note: 'For Macs with Apple silicon (M1 and later), macOS 11 or later', file: 'Tandem.dmg', done: 'Open it and drag Tandem to Applications. The first time, right-click Tandem and choose Open.' },
  'mac-intel': { name: 'Mac', note: 'For Intel Macs, macOS 11 or later', file: 'Tandem.dmg', done: 'Open it and drag Tandem to Applications. The first time, right-click Tandem and choose Open.' },
  linux: { name: 'Linux', note: 'AppImage for most 64-bit Linux desktops', file: 'Tandem.AppImage', done: 'Make it runnable (chmod +x) and open it. Prefer a package? The .deb is below.' },
  android: { name: 'Android', note: 'For Android 11 or later', file: 'Tandem.apk', done: 'Open it and allow installing from your browser if asked. Then open Tandem, sign in and turn it on in Settings > Accessibility.' },
};

class Component extends DCLogic {
  constructor(p) { super(p); const os = detectOs(); this.state = { os, phase: 'idle', got: 0, speed: 0, total: 0, name: OS[os].file, msg: '', wl: '' }; }
  componentDidMount() {
    if (this.state.os === 'mac-arm') macKind(k => { if (k && k !== this.state.os) { this.setState({ os: k }); this.info(k); } });
    this.info(this.state.os);
  }
  info(os) {
    fetch('/api/download?info=1&os=' + os).then(r => r.json()).then(j => {
      if (j && j.ok && os === this.state.os) {
        this.setState({ total: j.size / 1048576, name: j.name });
        TandemDC.setCfg({ FILE_SIZE: Math.round(j.size / 1048576) + ' MB', LATEST_VERSION: j.version });
      }
    }).catch(() => {});
  }
  componentWillUnmount() { if (this.ac) this.ac.abort(); }
  async run() {
    if (this.ac) this.ac.abort();
    const ac = new AbortController(); this.ac = ac;
    const os = this.state.os;
    this.setState({ phase: 'downloading', got: 0, speed: 0, msg: '' });
    let info = null;
    try { info = await (await fetch('/api/download?url=1&os=' + os, { signal: ac.signal })).json(); } catch (e) { if (ac.signal.aborted) return; }
    if (!info || !info.ok) { this.setState({ phase: 'error', msg: (info && info.error) || 'The download could not start. Try again in a minute.' }); return; }
    this.setState({ total: info.size / 1048576, name: info.name });
    try {
      const r = await fetch(info.url, { signal: ac.signal });
      if (!r.ok || !r.body) throw new Error('http ' + r.status);
      const reader = r.body.getReader(); const parts = []; let got = 0, lastT = performance.now(), lastGot = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        parts.push(value); got += value.length;
        const now = performance.now();
        if (now - lastT > 250) { this.setState({ got: got / 1048576, speed: (got - lastGot) / 1048576 / ((now - lastT) / 1000) }); lastT = now; lastGot = got; }
      }
      const url = URL.createObjectURL(new Blob(parts, { type: os === 'android' ? 'application/vnd.android.package-archive' : 'application/octet-stream' }));
      const a = document.createElement('a'); a.href = url; a.download = info.name; document.body.appendChild(a); a.click(); a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 120000);
      this.setState({ phase: 'done', got: got / 1048576 });
    } catch (e) {
      if (ac.signal.aborted) return;
      // The browser can't read the file directly (blocked by the file host): let it download it itself.
      window.location.href = '/api/download?os=' + os;
      this.setState({ phase: 'handoff' });
    }
  }
  renderVals() {
    const st = this.state, ph = st.phase, size = st.total || 0, os = OS[st.os] || OS.windows;
    const pct = ph === 'done' ? 100 : (size ? Math.min(99, Math.floor(st.got / size * 100)) : 0);
    const secs = st.speed > 0 ? Math.ceil((size - st.got) / st.speed) : 0;
    const left = ph === 'done' ? 'open it to install' : ph === 'handoff' ? 'see your browser' : ph === 'error' ? '' :
      (!st.speed ? 'starting…' : secs > 60 ? 'about ' + Math.ceil(secs / 60) + ' min left' : secs + ' s left');
    const shown = ph === 'done' || ph === 'handoff';
    return {
      show: ph !== 'idle', downloading: ph === 'downloading', done: shown || ph === 'error', pct: ph === 'handoff' ? 100 : pct,
      osName: os.name, osNote: os.note,
      title: ph === 'done' ? 'Download complete' : ph === 'handoff' ? 'Your browser is downloading it' : ph === 'error' ? 'That didn\u2019t work' : 'Downloading ' + st.name,
      sub: ph === 'done' ? os.done :
        ph === 'handoff' ? st.name + ' is saving to your Downloads folder. Open it when it finishes.' :
        ph === 'error' ? st.msg :
        st.got.toFixed(1) + ' MB of ' + (size ? size.toFixed(0) : '…') + ' MB \u00b7 ' + st.speed.toFixed(1) + ' MB/s',
      left,
      btnLabel: ph === 'downloading' ? 'Downloading\u2026 ' + pct + '%' : (shown ? 'Download again' : 'Download ' + st.name),
      start: (e) => { if (e && e.preventDefault) e.preventDefault(); if (this.state.phase !== 'downloading') this.run(); },
      cancel: () => { if (this.ac) this.ac.abort(); this.setState({ phase: 'idle', got: 0 }); },
      close: () => this.setState({ phase: 'idle', got: 0 }),
      wlMsg: st.wl,
      noop: (e) => { if (e && e.preventDefault) e.preventDefault(); }
    };
  }
}
TandemDC.mount(Component, {"sizeMb": 48});
