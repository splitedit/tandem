// The pill at the bottom of the screen: listening (with live mic bars), thinking, agents mode,
// a question that needs your Yes/No, done, or an error. Stop ends every agent.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const pill = document.getElementById('pill');
  const head = document.getElementById('head');
  const text = document.getElementById('text');
  const bars = Array.from(document.querySelectorAll('#bars i'));
  let shown = false;
  let arrive = 0;
  const HEADS = { listening: 'Listening', thinking: 'Thinking', agents: 'Agents mode', ask: 'Needs you', done: 'Done', error: 'Something went wrong' };

  T.event.listen('pill', (e) => {
    const p = e.payload;
    // Slide in when the pill appears, not on every status change.
    if (p.state === 'idle') shown = false;
    else if (!shown) { shown = true; arrive = Date.now(); }
    pill.className = 'pill ' + p.state + (shown && Date.now() - arrive < 600 ? ' in' : '');
    let h = HEADS[p.state] || '';
    if (p.state === 'agents' && p.count) h = p.count + (p.count === 1 ? ' agent working' : ' agents working');
    head.textContent = h;
    if (p.text || p.state !== 'agents') text.textContent = p.text || '';
    // A question is shown in full: measure it and ask for a window just tall enough.
    if (p.state === 'ask') requestAnimationFrame(() => requestAnimationFrame(fit));
  });
  const fit = () => {
    if (!pill.classList.contains('ask')) return;
    const h = Math.ceil(pill.getBoundingClientRect().height) + 36;
    T.core.invoke('pill_fit', { h });
  };
  window.addEventListener('resize', fit);
  T.event.listen('level', (e) => {
    const v = Math.max(0, Math.min(1, Number(e.payload) || 0));
    bars.forEach((b, i) => {
      const shape = 0.45 + 0.55 * Math.sin((i / (bars.length - 1)) * Math.PI);
      b.style.height = Math.round(4 + v * shape * 20 * (0.7 + Math.random() * 0.3)) + 'px';
    });
  });
  // A soft click the moment a spoken command is understood, before anything is said back.
  let ctx = null;
  T.event.listen('tick', () => {
    try {
      ctx = ctx || new (window.AudioContext || window.webkitAudioContext)();
      if (ctx.state === 'suspended') ctx.resume();
      const t = ctx.currentTime;
      const o = ctx.createOscillator();
      const g = ctx.createGain();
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
  document.getElementById('stop').onclick = () => T.core.invoke('stop_all');
  document.getElementById('yes').onclick = () => T.core.invoke('answer', { yes: true });
  document.getElementById('no').onclick = () => T.core.invoke('answer', { yes: false });
})();
