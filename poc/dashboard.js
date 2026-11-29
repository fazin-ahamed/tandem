// SPDX-License-Identifier: AGPL-3.0-only
const byId = id => document.getElementById(id);
const account = document.documentElement.dataset.mode === 'account';
const live = account || location.protocol === 'http:' && location.hostname === '127.0.0.1' && location.pathname === '/';
const names = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const weekdays = new Intl.DateTimeFormat(undefined, { weekday: 'long', month: 'short', day: 'numeric' });
const monthDay = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' });
let key = '';
let week = 0;
let selected = -1;
let dates;
let projects;
let request;
let loaded = '';
let paused = false;

const TOOL_NAMES = {
  claude: 'Claude Code', codex: 'Codex', copilot: 'Copilot CLI', omp: 'oh-my-pi', pi: 'pi', opencode: 'opencode',
  hermes: 'Hermes', cursor: 'Cursor agent', gemini: 'Gemini CLI', droid: 'Factory Droid', qwen: 'Qwen Code',
  kilo: 'Kilo CLI', amp: 'Amp', vscode: 'VS Code', wakatime: 'WakaTime editors',
};
const clockTime = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
const weekday = new Intl.DateTimeFormat(undefined, { weekday: 'short' });
const DOTS = 30;
const UNITS = [1, 2, 5, 10, 15, 20, 30, 60];
const dayButtons = names.map(name => {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'day';
  button.disabled = true;
  button.innerHTML = `<span class="stack" aria-hidden="true">${'<i class="dot"></i>'.repeat(DOTS)}</span>` +
    '<span class="day-time" aria-hidden="true"></span><span class="day-solo" aria-hidden="true"></span><span class="day-label"></span>';
  button.lastElementChild.textContent = name;
  byId('chart').append(button);
  return button;
});

function weekDates(offset) {
  const monday = new Date();
  monday.setHours(0, 0, 0, 0);
  monday.setDate(monday.getDate() - (monday.getDay() + 6) % 7 - offset * 7);
  return Array.from({ length: 8 }, (_, i) => {
    const date = new Date(monday);
    date.setDate(monday.getDate() + i);
    return date;
  });
}

const sum = values => values.reduce((total, value) => total + value, 0);

function duration(milliseconds) {
  const seconds = Math.floor(milliseconds / 1000);
  if (seconds < 60) return milliseconds > 0 && !seconds ? '<1s' : `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours}h ${minutes % 60}m` : `${minutes}m`;
}

function spokenDuration(milliseconds) {
  const seconds = Math.floor(milliseconds / 1000);
  if (seconds < 60) return `${seconds} ${seconds === 1 ? 'second' : 'seconds'}`;
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor(seconds / 60) % 60;
  return `${hours ? `${hours} ${hours === 1 ? 'hour' : 'hours'}, ` : ''}${minutes} ${minutes === 1 ? 'minute' : 'minutes'}`;
}

function shortDuration(milliseconds) {
  const minutes = Math.floor(milliseconds / 60_000);
  if (!minutes) return milliseconds > 0 ? '<1m' : '';
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h${String(minutes % 60).padStart(2, '0')}`;
}

function setStatus(text, state) {
  byId('status').textContent = text;
  byId('status').dataset.state = state;
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

// The recorder lists which editors and agents reported lately, which is how you can tell setup worked.
function showTools(tools) {
  const entries = Object.entries(tools || {});
  byId('tools').hidden = !entries.length;
  byId('tools-list').replaceChildren(...entries.map(([source, last]) => {
    const item = element('li', '');
    const when = new Date(last);
    const label = when.toDateString() === new Date().toDateString() ? clockTime.format(when) : weekday.format(when);
    const time = element('time', '', label);
    time.dateTime = when.toISOString();
    item.append(element('span', '', TOOL_NAMES[source] || source.replace(/^adapter:/, '')), time);
    return item;
  }));
}

function showMessage(message) {
  byId('message').textContent = message;
  byId('message').hidden = !message;
}

function showLocalTasks(counts) {
  const rows = projects.flatMap(({ id, label }) => {
    const totals = counts?.[id];
    if (!totals) return [];
    const row = document.createElement('li');
    const outcomes = [['Builds', totals.build_ok, totals.build_error], ['Tests', totals.test_ok, totals.test_error]];
    const summary = outcomes.filter(([, ok, error]) => ok || error).map(([name, ok, error]) =>
      `${name} · ${ok || 0} successful, ${error || 0} unsuccessful`).join(' · ');
    row.append(element('strong', '', label), document.createElement('br'), document.createTextNode(summary));
    return [row];
  });
  byId('local-task-results').hidden = !rows.length;
  byId('local-task-list').replaceChildren(...rows);
}

function render() {
  const perDay = field => names.map((_, index) => sum((projects || []).map(row => row[field]?.[index] || 0)));
  const totals = perDay('tracked_ms');
  const supportedTotals = perDay('human_supported_ms');
  const tandemTotals = perDay('tandem_ms');
  const soloTotals = perDay('agent_solo_ms');
  const weekTotal = sum(totals);
  const amount = values => selected < 0 ? sum(values) : values[selected];
  const rowAmount = (row, field) => row[field] ? amount(row[field]) : 0;
  const shown = amount(totals);
  const today = dates.slice(0, 7).findIndex(date => date.toDateString() === new Date().toDateString());
  // The hosted account doesn't receive agent time yet, so its view keeps the editor-support split.
  const agentAware = !account || Boolean(projects?.some(row => row.agent_solo_ms));
  document.querySelectorAll('[data-agent]').forEach(node => { node.hidden = !agentAware; });
  document.querySelectorAll('[data-account]').forEach(node => { node.hidden = agentAware; });
  byId('total').textContent = projects ? duration(shown) : '–';
  byId('period').textContent = selected < 0 ? (week === 0 ? 'This week' : 'Week total') : weekdays.format(dates[selected]);
  byId('tandem-value').textContent = projects ? duration(amount(tandemTotals)) : '–';
  byId('tandem-note').textContent = projects && !sum(tandemTotals) && !sum(soloTotals)
    ? 'No agent runs recorded yet' : 'Counted, part of your total';
  byId('solo-value').textContent = projects ? duration(amount(soloTotals)) : '–';
  byId('supported-value').textContent = projects ? duration(amount(supportedTotals)) : '–';
  byId('supported-share').hidden = !projects || !shown;
  byId('supported-share').textContent = shown ? `${Math.round(amount(supportedTotals) / shown * 100)}%` : '';
  byId('clear').hidden = selected < 0;

  const longest = Math.max(0, ...totals.map((value, index) => value + soloTotals[index])) / 60_000;
  const unit = UNITS.find(minutes => longest / minutes <= DOTS) || Math.ceil(longest / DOTS);
  byId('dot-unit').textContent = longest ? `1 dot = ${unit} min` : '';
  const dots = value => value ? Math.max(1, Math.round(value / 60_000 / unit)) : 0;
  dayButtons.forEach((button, index) => {
    button.disabled = !projects;
    const counted = dots(totals[index]);
    const strong = Math.min(counted, dots(agentAware ? totals[index] - tandemTotals[index] : supportedTotals[index]));
    const hollow = dots(soloTotals[index]);
    // Bottom up: your time, then time with the agent, then the agent alone.
    const [first, second] = agentAware ? ['is-you', 'is-tandem'] : ['is-supported', 'is-inferred'];
    [...button.firstElementChild.children].forEach((dot, position) => {
      const kind = position < strong ? first : position < counted ? second : position < counted + hollow ? 'is-solo' : '';
      dot.className = kind ? `dot ${kind}` : 'dot';
    });
    button.children[1].textContent = projects ? shortDuration(totals[index]) || '0m' : '–';
    button.children[2].textContent = shortDuration(soloTotals[index]);
    button.classList.toggle('is-today', index === today);
    const spoken = [weekdays.format(dates[index]), `${spokenDuration(totals[index])} counted`];
    if (tandemTotals[index]) spoken.push(`${spokenDuration(tandemTotals[index])} of it with your agent`);
    if (soloTotals[index]) spoken.push(`${spokenDuration(soloTotals[index])} agent alone, not counted`);
    button.setAttribute('aria-label', spoken.join(', '));
    button.setAttribute('aria-pressed', String(index === selected));
  });
  const marked = selected < 0 ? today : selected;
  [...byId('grid-head').children].slice(1, 8).forEach((cell, index) => cell.classList.toggle('is-marked', index === marked));

  const showConfigured = live && !account && week === 0 && selected < 0;
  const rows = (projects || []).filter(row => showConfigured || amount(row.tracked_ms) > 0 || rowAmount(row, 'agent_solo_ms') > 0);
  rows.sort((a, b) => amount(b.tracked_ms) - amount(a.tracked_ms) || a.label.localeCompare(b.label));
  byId('projects').replaceChildren(...rows.map(row => {
    // The tone follows the server's project order so a row keeps its colour when days are filtered.
    const item = element('li', `project tone-${projects.indexOf(row) % 5}`);
    const who = element('span', 'project-who');
    const marker = element('span', 'project-marker', [...row.label.trim()][0]?.toUpperCase() || '?');
    marker.setAttribute('aria-hidden', 'true');
    who.append(marker, element('span', 'project-name', row.label));
    const cells = element('span', 'cells');
    cells.setAttribute('aria-hidden', 'true');
    const alone = index => row.agent_solo_ms?.[index] || 0;
    cells.append(...row.tracked_ms.map((value, index) => {
      const solo = alone(index);
      const state = value ? (solo ? ' is-on has-solo' : ' is-on') : solo ? ' is-solo' : index > 4 ? ' is-rest' : '';
      const cell = element('span', `cell${state}${index === marked ? ' is-marked' : ''}`, shortDuration(value || solo));
      cell.title = `${weekdays.format(dates[index])}: ${duration(value)} counted${solo ? `, ${duration(solo)} agent alone` : ''}`;
      return cell;
    }));
    const days = element('span', 'sr-only', row.tracked_ms.map((value, index) => [
      value ? `${names[index]} ${spokenDuration(value)}` : '',
      alone(index) ? `${names[index]} ${spokenDuration(alone(index))} agent alone, not counted` : '',
    ].filter(Boolean).join(', ')).filter(Boolean).join(', '));
    const time = element('span', 'duration', amount(row.tracked_ms) ? duration(amount(row.tracked_ms))
      : rowAmount(row, 'agent_solo_ms') ? '0m' : 'No time yet');
    if (rowAmount(row, 'agent_solo_ms')) time.append(element('small', '', `${duration(rowAmount(row, 'agent_solo_ms'))} alone`));
    item.append(who, cells, days, time);
    return item;
  }));
  byId('empty').hidden = !projects || showConfigured || rows.length > 0;

  const parts = rows.filter(row => amount(row.tracked_ms));
  byId('split').hidden = !parts.length;
  byId('split-bar').replaceChildren(...parts.map(row => {
    const part = element('span', `tone-${projects.indexOf(row) % 5}`);
    part.style.flexGrow = amount(row.tracked_ms) / shown;
    return part;
  }));
  byId('split-list').replaceChildren(...parts.map(row => {
    const item = element('li', `tone-${projects.indexOf(row) % 5}`);
    const share = amount(row.tracked_ms) / shown * 100;
    item.append(element('i', ''), element('span', '', row.label), element('b', '', share < 1 ? '<1%' : `${Math.round(share)}%`));
    return item;
  }));
  byId('capture-next').hidden = !projects || !showConfigured || weekTotal > 0;
  if (!byId('capture-next').hidden) {
    let title = 'Waiting for activity';
    let help = 'Send a prompt in a connected agent, or edit in a connected editor. Run tandem doctor to check connections.';
    if (!rows.length) {
      title = 'Waiting for your first project';
      help = 'Work in any git project with a connected tool and it appears here. You can also choose Add project.';
    } else if (paused) {
      title = 'Tracking is paused';
      help = 'Choose Resume tracking before testing your editor.';
    } else if (!byId('editor-status').hidden) {
      title = 'VS Code activity received';
      help = 'Keep editing or moving the cursor in the same focused window to see time here.';
    }
    if (byId('capture-step').textContent !== title) byId('capture-step').textContent = title;
    if (byId('capture-step-help').textContent !== help) byId('capture-step-help').textContent = help;
  }
}

async function refresh() {
  if ((!account && !key) || request || document.hidden) return;
  const pending = new AbortController();
  request = pending;
  const bounds = dates.map(Number).join(',');
  try {
    const response = await fetch(`/v1/dashboard/week?bounds=${bounds}`, {
      signal: pending.signal,
      headers: account ? {} : { Authorization: `Bearer ${key}` },
      cache: 'no-store',
    });
    if (pending.signal.aborted) return;
    if (response.status === 401) {
      key = '';
      projects = undefined;
      showTools();
      render();
      if (account) { location.replace('/login'); return; }
      try { sessionStorage.removeItem('tandem-dashboard-key'); } catch {}
      updateProjectChoices([]);
      byId('add-project').hidden = true;
      byId('add-project').setAttribute('aria-expanded', 'false');
      byId('project-form').hidden = true;
      byId('project-form').reset();
      byId('project-status').textContent = '';
      byId('editor-setup').hidden = true;
      byId('editor-code').value = '';
      byId('sync-setup').hidden = true;
      byId('sync-code').value = '';
      byId('capture-toggle').hidden = true;
      setStatus('Link expired', 'off');
      showMessage('Open the private dashboard link printed by the running recorder.');
      return;
    }
    if (!response.ok) throw new Error('Recorder unavailable');
    const body = await response.text();
    if (pending.signal.aborted) return;
    if (loaded !== body) {
      const data = JSON.parse(body);
      projects = data.projects;
      showTools(data.tools);
      if (!account) {
        showLocalTasks(data.local_task_counts_30_utc_days);
        updateProjectChoices(data.projects);
        byId('editor-setup').hidden = !data.editor_setup;
        byId('editor-status').hidden = !data.editor_observed;
        showCapture(data.paused);
      }
      loaded = body;
      render();
    }
    setStatus(account ? 'Private account' : paused ? 'Tracking paused' : 'Recording automatically', paused ? 'paused' : 'on');
    showMessage('');
  } catch (error) {
    if (error.name === 'AbortError') return;
    setStatus(account ? 'Sync unavailable' : 'Recorder offline', 'off');
    showMessage(projects ? 'Showing the last available totals. Reconnecting…' :
      account ? 'Activity is temporarily unavailable.' : 'Start the local recorder to see your time.');
  } finally {
    if (request === pending) request = undefined;
  }
}

function showWeek() {
  request?.abort();
  request = undefined;
  projects = undefined;
  loaded = '';
  selected = -1;
  dates = weekDates(week);
  byId('dates').textContent = `${monthDay.format(dates[0])} – ${monthDay.format(dates[6])}`;
  byId('previous').disabled = week >= 4;
  byId('next').disabled = week === 0;
  render();
  void refresh();
}

function showCapture(value) {
  paused = value === true;
  const button = byId('capture-toggle');
  button.hidden = false;
  button.textContent = paused ? 'Resume tracking' : 'Pause';
  if (paused) button.removeAttribute('aria-label');
  else button.setAttribute('aria-label', 'Pause tracking');
  byId('status').classList.toggle('capture-paused', paused);
}

async function toggleCapture() {
  const button = byId('capture-toggle');
  if (button.hasAttribute('aria-disabled')) return;
  button.setAttribute('aria-disabled', 'true');
  try {
    const response = await fetch('/v1/dashboard/capture', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${key}` },
      body: JSON.stringify({ paused: !paused }),
    });
    const result = await response.json();
    if (!response.ok) throw new Error(result.error);
    if (!key) return;
    request?.abort();
    request = undefined;
    showCapture(result.paused);
    setStatus(paused ? 'Tracking paused' : 'Recording automatically', paused ? 'paused' : 'on');
    await refresh();
  } catch (error) {
    showMessage(error instanceof TypeError ? 'Could not reach the recorder. Try again.' : error.message);
  } finally {
    button.removeAttribute('aria-disabled');
  }
}

dayButtons.forEach((button, index) => button.addEventListener('click', () => {
  selected = selected === index ? -1 : index;
  render();
}));
byId('clear').addEventListener('click', () => {
  const previous = selected;
  selected = -1;
  render();
  dayButtons[previous]?.focus();
});

function updateProjectChoices(rows) {
  const choices = rows.filter(row => row.id).map(row => [row.id, row.label]);
  const select = byId('project-existing');
  const signature = JSON.stringify(choices);
  if (select.dataset.projects === signature) return;
  const selected = select.value;
  select.dataset.projects = signature;
  select.replaceChildren(new Option('Add a project', ''), ...choices.map(([id, label]) => new Option(label, id)));
  if (choices.some(([id]) => id === selected)) select.value = selected;
  byId('project-choice').hidden = !choices.length;
  byId('add-project').textContent = choices.length ? 'Manage folders' : 'Add project';
}

function enableProjectSetup() {
  const toggle = byId('add-project');
  const form = byId('project-form');
  const name = byId('project-name');
  const existing = byId('project-existing');
  const root = byId('project-root');
  const error = byId('project-error');
  const status = byId('project-status');
  const submit = form.querySelector('button[type="submit"]');
  function updateForm() {
    const moving = Boolean(existing.value);
    form.classList.toggle('moving', moving);
    name.closest('label').hidden = moving;
    name.disabled = moving;
    submit.textContent = moving ? 'Update folder' : 'Track folder';
    byId('project-help').textContent = moving ? 'Paste the new path. Your project history and account link stay intact.' :
      'Paste the full path to a project folder. The path stays on this device.';
    error.hidden = true;
  }

  toggle.hidden = false;
  toggle.addEventListener('click', () => {
    form.hidden = !form.hidden;
    toggle.setAttribute('aria-expanded', String(!form.hidden));
    if (!form.hidden) {
      status.textContent = '';
      (byId('project-choice').hidden ? name : existing).focus();
    }
  });
  existing.addEventListener('change', () => {
    root.value = '';
    updateForm();
  });
  form.addEventListener('submit', async event => {
    event.preventDefault();
    const project = existing.value;
    submit.disabled = true;
    toggle.disabled = true;
    existing.disabled = true;
    error.hidden = true;
    try {
      const response = await fetch('/v1/dashboard/projects', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${key}` },
        body: JSON.stringify(project ? { project, root: root.value } : { label: name.value, root: root.value }),
      });
      const result = await response.json();
      if (!response.ok) {
        error.textContent = result.error;
        error.hidden = false;
        return;
      }
      form.reset();
      updateForm();
      form.hidden = true;
      toggle.setAttribute('aria-expanded', 'false');
      status.textContent = project ? `Updated the folder for ${result.label}.` : `Saved the folder for ${result.label}.`;
      week = 0;
      showWeek();
    } catch {
      error.textContent = 'Could not reach the recorder. Try again.';
      error.hidden = false;
    } finally {
      submit.disabled = false;
      toggle.disabled = false;
      existing.disabled = false;
      if (form.hidden) toggle.focus();
    }
  });
}

async function copyEditorCode() {
  const button = byId('editor-copy');
  const field = byId('editor-code');
  const status = byId('editor-copy-status');
  button.disabled = true;
  try {
    const response = await fetch('/v1/dashboard/editor', {
      headers: { Authorization: `Bearer ${key}` },
      cache: 'no-store',
    });
    if (!response.ok) throw new Error();
    const { code } = await response.json();
    try {
      await navigator.clipboard.writeText(code);
      status.textContent = 'Editor code copied.';
    } catch {
      field.value = code;
      field.hidden = false;
      field.focus();
      field.select();
      status.textContent = 'Copy the selected editor code.';
    }
  } catch {
    status.textContent = 'Open the current private dashboard link and try again.';
  } finally {
    button.disabled = false;
  }
}

function enableEvidencePreview() {
  const details = byId('evidence-setup');
  const form = byId('evidence-preview');
  const file = byId('evidence-file');
  const submit = form.querySelector('button');
  const result = byId('evidence-result');
  const windows = byId('evidence-windows');
  const manual = byId('evidence-manual');
  const packetField = byId('evidence-packet');
  const error = byId('evidence-error');
  const status = byId('evidence-status');
  const utc = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'medium', timeZone: 'UTC' });
  let revision = 0;

  function clear() {
    revision++;
    result.hidden = true;
    error.hidden = true;
    manual.hidden = true;
    packetField.value = '';
    windows.replaceChildren();
    status.textContent = '';
  }

  details.hidden = false;
  details.addEventListener('toggle', () => {
    if (details.open) return;
    form.reset();
    clear();
  });
  file.addEventListener('change', clear);
  form.addEventListener('submit', async event => {
    event.preventDefault();
    clear();
    const current = revision;
    submit.disabled = true;
    try {
      const selectedFile = file.files[0];
      if (!selectedFile || selectedFile.size > 4096) throw new Error('Choose a valid Tandem evidence request.');
      const body = await selectedFile.text();
      if (current !== revision) return;
      const response = await fetch('/v1/dashboard/evidence', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${key}` },
        body,
      });
      const packet = await response.json();
      if (current !== revision) return;
      if (!response.ok) throw new Error(packet.error);
      if (packet.kind === 'unattended') {
        for (const run of packet.runs) {
          const row = document.createElement('li');
          row.append(element('strong', '', `${utc.format(run.start_s * 1000)} – ${utc.format(run.end_s * 1000)} UTC`),
            element('p', '', `${duration((run.end_s - run.start_s) * 1000)} of unattended agent run on this project`));
          windows.append(row);
        }
        const total = sum(packet.runs.map(run => run.end_s - run.start_s));
        packetField.value = JSON.stringify(packet);
        result.hidden = false;
        status.textContent = `${duration(total * 1000)} in ${packet.runs.length} ${packet.runs.length === 1 ? 'run' : 'runs'}. ` +
          'The packet adds only these times. Check them, since the recorder can’t tell when an agent waited for permission. ' +
          'Then paste the packet into your submission.';
        return;
      }
      const samples = new Map(packet.samples.map(sample => [sample.position, sample]));
      for (const window of JSON.parse(body).windows) {
        const row = document.createElement('li');
        const range = document.createElement('strong');
        range.textContent = `${utc.format(window.start_s * 1000)} – ${utc.format(window.end_s * 1000)} UTC`;
        const sample = samples.get(window.position);
        row.append(range, sample ? `Editor heartbeats: ${sample.editor} · Direct interactions: ${sample.interaction} · ` +
          `Agent starts: ${sample.agent_start} · Agent stops: ${sample.agent_stop}` : 'Expired on this device.');
        if (sample?.seconds) {
          const seconds = sample.seconds;
          const unclassified = window.end_s - window.start_s - sum(Object.values(seconds));
          row.append(element('p', '', `Editor-supported ${seconds.supported} s, plus ${seconds.supported_with_agent} s during an observed agent run. ` +
            `Inferred ${seconds.inferred} s, plus ${seconds.inferred_with_agent} s during an observed agent run. ` +
            `Agent running without counted time on this project ${seconds.agent_without_counted_time} s. ` +
            `Unclassified by this recorder ${unclassified} s.`));
        }
        windows.append(row);
      }
      packetField.value = JSON.stringify(packet);
      result.hidden = false;
      status.textContent = 'Preview ready. Paste the packet into your submission to attach it.';
    } catch (problem) {
      if (current !== revision) return;
      error.textContent = problem instanceof TypeError ? 'Could not reach the recorder. Try again.' : problem.message;
      error.hidden = false;
    } finally {
      submit.disabled = false;
    }
  });
  byId('evidence-copy').addEventListener('click', async () => {
    const current = revision;
    try {
      await navigator.clipboard.writeText(packetField.value);
      if (current === revision) status.textContent = 'Evidence packet copied.';
    } catch {
      if (current !== revision) return;
      manual.hidden = false;
      packetField.focus();
      packetField.select();
      status.textContent = 'Copy the selected evidence packet.';
    }
  });
}

function enableAccountSync() {
  const details = byId('sync-setup');
  const preview = byId('sync-preview');
  const confirm = byId('sync-confirm');
  const code = byId('sync-code');
  const accountText = byId('sync-account');
  const mappings = byId('sync-mappings');
  const active = byId('sync-active');
  const link = byId('sync-link');
  const error = byId('sync-error');
  const disconnect = byId('sync-disconnect');
  const retry = byId('sync-retry');
  const health = byId('sync-health');
  const last = byId('sync-last');
  const history = byId('sync-history');
  const path = '/v1/dashboard/sync';
  let busy = false;
  let opening = 0;
  let origin = null;
  let polling = false;

  function show(nextOrigin) {
    origin = nextOrigin;
    active.hidden = !origin;
    preview.hidden = Boolean(origin);
    confirm.hidden = true;
    mappings.replaceChildren();
    link.textContent = origin || '';
    link.href = origin ? origin + '/settings' : '';
    health.textContent = '';
    last.hidden = true;
    code.value = '';
    history.checked = false;
  }

  function showHealth(data) {
    if (!data.origin) return;
    const queued = data.pending_days
      ? `${data.pending_days} ${data.pending_days === 1 ? 'day' : 'days'} waiting to upload.`
      : '';
    const message = {
      waiting: 'Waiting for the first upload.',
      ready: queued ? '' : 'No uploads pending.',
      retry: 'Sync interrupted. Tandem will retry.',
      clock: 'Device clock moved backward. Sync will retry when it catches up.',
      rejected: 'The server rejected some updates. They are still saved here.',
      reconnect: 'The server rejected this device key. Disconnect and pair again.',
    }[data.outcome];
    const summary = [message, queued].filter(Boolean).join(' ');
    if (health.textContent !== summary) health.textContent = summary;
    last.hidden = !data.last_upload;
    if (data.last_upload) {
      const stamp = 'Last upload ' + new Date(data.last_upload * 1000).toLocaleString();
      if (last.textContent !== stamp) last.textContent = stamp;
    }
  }

  async function send(payload) {
    const response = await fetch(path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${key}` },
      body: JSON.stringify(payload),
    });
    const body = await response.json();
    if (!response.ok) throw new Error(body.error || 'Sync settings are unavailable.');
    return body;
  }

  function handle(control, work) {
    if (busy) return;
    busy = true;
    opening++;
    control.disabled = true;
    error.hidden = true;
    void work().catch(problem => {
      error.textContent = problem instanceof TypeError ? 'Could not reach the recorder. Try again.' : problem.message;
      error.hidden = false;
    }).finally(() => {
      busy = false;
      control.disabled = false;
    });
  }

  details.hidden = false;
  async function refreshSync() {
    if (!details.open || details.hidden || document.hidden || busy || polling) return;
    polling = true;
    const version = opening;
    try {
      const response = await fetch(path, { headers: { Authorization: `Bearer ${key}` }, cache: 'no-store' });
      if (!response.ok) throw new Error();
      const data = await response.json();
      if (version !== opening || busy) return;
      if (data.origin !== origin) show(data.origin);
      showHealth(data);
    } catch {
      if (version === opening && !active.hidden) health.textContent = 'Recorder unavailable.';
    } finally {
      polling = false;
    }
  }
  setInterval(refreshSync, 4000);
  details.addEventListener('toggle', () => {
    opening++;
    if (details.open) {
      void refreshSync();
    } else {
      code.value = '';
      confirm.hidden = true;
      mappings.replaceChildren();
      error.hidden = true;
    }
  });

  preview.addEventListener('submit', event => {
    event.preventDefault();
    const ticket = code.value;
    handle(event.submitter, async () => {
      const result = await send({ ticket });
      if (!details.open || code.value !== ticket) return;
      if (!result.folders.length) throw new Error('Add a tracked folder on this device first.');
      if (!result.projects.length) throw new Error('Add a project in your Tandem account first.');
      accountText.textContent = `Sync to @${result.handle} on ${result.origin}.`;
      mappings.replaceChildren(...result.folders.map(folder => {
        const label = document.createElement('label');
        label.htmlFor = 'sync-project-' + folder.id;
        label.textContent = folder.label;
        const select = document.createElement('select');
        select.id = label.htmlFor;
        select.name = folder.id;
        select.append(new Option('Keep on this device', ''), ...result.projects.map(project => new Option(project.label, project.id)));
        const row = document.createElement('div');
        row.append(label, select);
        return row;
      }));
      history.checked = false;
      confirm.hidden = false;
      confirm.querySelector('select').focus();
    });
  });
  code.addEventListener('input', () => { confirm.hidden = true; mappings.replaceChildren(); });
  confirm.addEventListener('submit', event => {
    event.preventDefault();
    const mapping = Object.fromEntries([...new FormData(confirm)].filter(([, remote]) => remote));
    handle(event.submitter, async () => {
      if (!Object.keys(mapping).length) throw new Error('Choose an account project for at least one folder.');
      const result = await send({ ticket: code.value, mapping, history: history.checked });
      show(result.origin);
      showHealth({ ...result, outcome: 'waiting' });
      link.focus();
    });
  });
  disconnect.addEventListener('click', () => {
    handle(disconnect, async () => {
      await send({ disconnect: true });
      show(null);
      code.focus();
    });
  });
  retry.addEventListener('click', () => {
    handle(retry, async () => {
      const result = await send({ retry: true });
      if (result.origin) health.textContent = 'Sync requested.';
    });
  });
}

if (live) {
  const dashboardKey = /^#key=([\w-]{43})$/;
  if (!account) window.addEventListener('hashchange', () => {
    if (dashboardKey.test(location.hash)) location.reload();
  });
  const supplied = !account && dashboardKey.exec(location.hash);
  if (supplied) {
    key = supplied[1];
    history.replaceState(null, '', '/');
  }
  if (!account) try {
    if (supplied) sessionStorage.setItem('tandem-dashboard-key', key);
    else key = sessionStorage.getItem('tandem-dashboard-key') || '';
  } catch {}
  if (account) {
    byId('settings-link').hidden = false;
    byId('submissions-link').hidden = false;
    byId('source-link').hidden = document.documentElement.dataset.source !== 'available';
    byId('privacy-copy').textContent = 'Paired devices sync project time privately. Prompts, code, and detailed observations stay on the device.';
  }
  if (account || key) {
    if (!account) {
      enableProjectSetup();
      enableAccountSync();
      enableEvidencePreview();
      byId('capture-help').hidden = false;
      byId('capture-toggle').addEventListener('click', toggleCapture);
      byId('editor-copy').addEventListener('click', copyEditorCode);
      byId('editor-setup').addEventListener('toggle', event => {
        if (event.currentTarget.open) return;
        byId('editor-code').value = '';
        byId('editor-code').hidden = true;
        byId('editor-copy-status').textContent = '';
      });
    }
    byId('week-nav').hidden = false;
    byId('previous').addEventListener('click', () => { week += 1; showWeek(); });
    byId('next').addEventListener('click', () => { week -= 1; showWeek(); });
    document.addEventListener('visibilitychange', refresh);
    setInterval(() => {
      if (document.hidden) return;
      if (dates[0].getTime() !== weekDates(week)[0].getTime()) showWeek();
      else void refresh();
    }, 8000);
  } else {
    setStatus('Access required', 'off');
    showMessage('Open the private dashboard link printed by the running recorder.');
  }
  showWeek();
} else {
  dates = Array.from({ length: 8 }, (_, i) => new Date(2026, 10, 16 + i));
  // Minutes per day: counted, then the part with an agent, then the agent alone.
  projects = [
    ['Bento Engine', [115, 70, 175, 57, 135, 0, 55], .72, [60, 30, 95, 20, 70, 0, 25], [25, 40, 30, 15, 45, 0, 20]],
    ['Tiny Radio', [20, 0, 55, 95, 16, 45, 0], .58, [0, 0, 20, 35, 0, 15, 0], [0, 0, 15, 30, 0, 10, 0]],
    ['Garden Map', [0, 80, 0, 40, 49, 0, 32], .81, [0, 25, 0, 10, 20, 0, 0], [0, 20, 20, 0, 10, 0, 0]],
  ].map(([label, minutes, share, together, alone]) => ({
    label,
    tracked_ms: minutes.map(value => value * 60_000),
    human_supported_ms: minutes.map(value => Math.round(value * share) * 60_000),
    tandem_ms: together.map(value => value * 60_000),
    agent_solo_ms: alone.map(value => value * 60_000),
  }));
  setStatus('Demo data', 'on');
  showTools({ claude: Date.now() - 4 * 60_000, vscode: Date.now() - 40 * 60_000, codex: Date.now() - 26 * 3_600_000,
    omp: Date.now() - 2 * 86_400_000 });
  // A preview of the setup rows. Their controls need a running recorder.
  for (const id of ['editor-setup', 'sync-setup', 'evidence-setup']) {
    byId(id).hidden = false;
    byId(id).querySelectorAll('button, input').forEach(control => { control.disabled = true; });
  }
  byId('demo-date').hidden = false;
  byId('demo-date').textContent = `${monthDay.format(dates[0])} – ${monthDay.format(dates[6])}`;
  byId('privacy-copy').textContent = 'This demo shows sample projects. The live recorder keeps detailed project activity on your device.';
  render();
}
