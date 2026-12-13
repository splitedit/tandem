// The type box: a small bar to type a request instead of saying it. Ctrl+Alt+Space (or the tray
// menu) opens it, Enter sends it to the agents like a spoken request, Esc or clicking away closes it.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const input = document.getElementById('q');
  let openedAt = 0;
  const close = () => {
    input.value = '';
    T.core.invoke('close_typebox');
  };
  T.event.listen('typebox-open', () => {
    openedAt = Date.now();
    input.value = '';
    setTimeout(() => input.focus(), 30);
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      const text = input.value.trim();
      input.value = '';
      if (text) T.core.invoke('submit_text', { text });
      else T.core.invoke('close_typebox');
    } else if (e.key === 'Escape') {
      e.preventDefault();
      close();
    }
  });
  // Clicking another window closes it, but not in the first moments while it is still taking focus.
  window.addEventListener('blur', () => {
    setTimeout(() => {
      if (Date.now() - openedAt > 600 && !document.hasFocus()) close();
    }, 120);
  });
})();
