// The Agents window: lists saved agents and the notes about the person, and saves them back.
(function () {
  const T = window.__TAURI__;
  if (!T) return;
  const $ = (id) => document.getElementById(id);
  let book = { agents: [], facts: [], daily_limit: 30 };

  function status(t) {
    $('status').textContent = t || '';
  }

  function field(label, el) {
    const row = document.createElement('div');
    row.className = 'row';
    const l = document.createElement('label');
    l.textContent = label;
    row.appendChild(l);
    row.appendChild(el);
    return row;
  }

  function render() {
    const box = $('agents');
    box.textContent = '';
    book.agents.forEach((a, i) => {
      const card = document.createElement('div');
      card.className = 'card';
      const name = document.createElement('input');
      name.type = 'text';
      name.value = a.name || '';
      name.placeholder = 'Invoice checker';
      name.oninput = () => (a.name = name.value);
      const job = document.createElement('textarea');
      job.value = a.job || '';
      job.placeholder = 'What it should do, like you would say it';
      job.oninput = () => (a.job = job.value);
      const sch = document.createElement('input');
      sch.type = 'text';
      sch.value = a.schedule || 'manual';
      sch.oninput = () => (a.schedule = sch.value);
      card.appendChild(field('Name', name));
      card.appendChild(field('Job', job));
      card.appendChild(field('Schedule', sch));
      const row = document.createElement('div');
      row.className = 'row';
      const on = document.createElement('input');
      on.type = 'checkbox';
      on.checked = a.enabled !== false;
      on.onchange = () => (a.enabled = on.checked);
      const onl = document.createElement('label');
      onl.textContent = 'On';
      onl.style.width = 'auto';
      const run = document.createElement('button');
      run.textContent = 'Run now';
      run.onclick = async () => {
        if (!a.id) return status('Press Save first, then Run now.');
        try {
          await T.core.invoke('agent_run_now', { id: a.id });
          status('Started ' + (a.name || 'the agent') + '.');
        } catch (e) {
          status(String(e));
        }
      };
      const del = document.createElement('button');
      del.textContent = 'Remove';
      del.onclick = () => {
        book.agents.splice(i, 1);
        render();
        status('Removed. Press Save to keep it that way.');
      };
      row.appendChild(on);
      row.appendChild(onl);
      row.appendChild(run);
      row.appendChild(del);
      card.appendChild(row);
      if (a.last_result) {
        const last = document.createElement('div');
        last.className = 'last';
        last.textContent = 'Last result: ' + a.last_result;
        card.appendChild(last);
      }
      box.appendChild(card);
    });
    $('facts').value = (book.facts || []).map((f) => f.text).join('\n');
    $('limit').value = book.daily_limit || 30;
    $('today').textContent = book.runs_today ? book.runs_today + ' scheduled runs today' : '';
  }

  async function load() {
    try {
      book = (await T.core.invoke('agents_get')) || book;
      book.agents = book.agents || [];
      book.facts = book.facts || [];
      render();
    } catch (e) {
      status(String(e));
    }
  }

  $('add').onclick = () => {
    book.agents.push({ id: 0, name: '', job: '', schedule: 'manual', enabled: true });
    render();
  };

  $('save').onclick = async () => {
    const facts = $('facts')
      .value.split('\n')
      .map((t) => t.trim())
      .filter(Boolean)
      .map((text) => ({ id: 0, text }));
    const data = {
      agents: book.agents,
      facts,
      daily_limit: Math.max(1, Math.min(500, parseInt($('limit').value, 10) || 30)),
    };
    try {
      book = await T.core.invoke('agents_save', { data });
      render();
      status('Saved.');
    } catch (e) {
      status(String(e));
    }
  };

  T.event.listen('agents-open', load);
  load();
})();
