// Draws the buddy cursor by your mouse, each agent's cursor and the coloured "working" frame
// around the app it controls. Everything here is display only: clicks pass straight through.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const layer = document.getElementById('layer');
  const buddy = document.getElementById('buddy');
  const cursors = {};
  const wins = {};
  const arrow = (c) =>
    '<svg viewBox="0 0 24 24"><path d="M4 2.5l15 9.2-6.4 1.6 3.6 7.1-2.6 1.3-3.6-7.2L4 19.2z" fill="' + c + '" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>';
  const esc = (s) => String(s || '').replace(/[&<>"]/g, (ch) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[ch]));

  T.event.listen('buddy', (e) => {
    buddy.style.transform = 'translate(' + (e.payload.x + 14) + 'px,' + (e.payload.y + 16) + 'px)';
  });
  T.event.listen('pill', (e) => {
    buddy.classList.toggle('listening', e.payload.state === 'listening');
  });
  T.event.listen('cursor', (e) => {
    const c = e.payload;
    let el = cursors[c.id];
    if (!el) {
      el = document.createElement('div');
      el.className = 'cur';
      el.innerHTML = arrow(c.color) + '<span class="tag"></span>';
      el.querySelector('.tag').style.background = c.color;
      layer.appendChild(el);
      cursors[c.id] = el;
    }
    el.querySelector('.tag').textContent = c.name + ' · ' + c.label;
    el.style.transform = 'translate(' + c.x + 'px,' + c.y + 'px)';
  });
  T.event.listen('agentwin', (e) => {
    const w = e.payload;
    let el = wins[w.id];
    if (!el) {
      el = document.createElement('div');
      el.className = 'win';
      el.innerHTML = '<div class="bar"></div>';
      layer.insertBefore(el, layer.firstChild);
      wins[w.id] = el;
    }
    el.style.borderColor = w.color;
    el.style.left = w.x + 'px';
    el.style.top = w.y + 'px';
    el.style.width = w.w + 'px';
    el.style.height = w.h + 'px';
    el.classList.toggle('done', w.status === 'done');
    const bar = el.querySelector('.bar');
    bar.style.background = w.color;
    const what = { working: 'Tandem is working in ', waiting: 'Waiting for you in ', done: 'Finished in ', failed: 'Stopped in ' }[w.status] || '';
    bar.innerHTML = (w.status === 'working' ? '<span class="spin"></span>' : '') + esc(what + w.app + ' · ' + w.name);
  });
  T.event.listen('clear', () => {
    layer.innerHTML = '';
    for (const k of Object.keys(cursors)) delete cursors[k];
    for (const k of Object.keys(wins)) delete wins[k];
  });
})();
