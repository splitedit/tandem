// The approval card ("remy · needs your ok"): shown when Remy asks before a risky step.
(function () {
  const { call, on } = window.TDM;
  let card = null, tick = 0;
  function show(c) {
    card = c;
    if (!c) return;
    document.getElementById('rv-h').textContent = c.label || 'Remy wants to go ahead.';
    document.getElementById('rv-p').textContent = c.reason || c.context || '';
    clearInterval(tick);
    tick = setInterval(() => {
      const s = Math.max(0, Math.round(((c.expires || 0) - Date.now()) / 1000));
      document.getElementById('clock').textContent = c.expires ? s + ' s' : '';
    }, 500);
    setTimeout(() => document.getElementById('yes').focus(), 50);
  }
  async function answer(allow) {
    if (!card) return;
    const nonce = card.nonce; card = null; clearInterval(tick);
    try { await call('review', { nonce, allow }); } catch (e) {}
  }
  document.getElementById('yes').addEventListener('click', () => answer(true));
  document.getElementById('no').addEventListener('click', () => answer(false));
  window.addEventListener('keydown', (e) => { if (e.key === 'Escape') answer(false); });
  on('review', show);
  call('card').then(show).catch(() => {});
})();
