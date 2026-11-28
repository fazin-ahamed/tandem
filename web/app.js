// SPDX-License-Identifier: AGPL-3.0-only
(function runPlyPrototype() {
  'use strict';

  const model = window.PlyModel;
  const $ = id => document.getElementById(id);
  const svgNS = 'http://www.w3.org/2000/svg';
  const state = {
    session: null,
    audits: [],
    label: {
      sourceSession: null,
      session: null,
      annotator: '',
      windows: [],
      current: 0,
      recordingUrl: null,
      recordingAttached: false,
      exported: false,
    },
  };

  function node(tag, className, text) {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (text !== undefined) element.textContent = text;
    return element;
  }

  function svgNode(tag, attributes, text) {
    const element = document.createElementNS(svgNS, tag);
    for (const [key, value] of Object.entries(attributes || {})) element.setAttribute(key, String(value));
    if (text !== undefined) element.textContent = text;
    return element;
  }

  function safeStorageRead(sessionId) {
    try {
      const value = JSON.parse(localStorage.getItem(`ply.audit.${sessionId}`) || '[]');
      return Array.isArray(value) ? value : [];
    } catch {
      return [];
    }
  }

  function safeStorageWrite(sessionId, audits) {
    try {
      localStorage.setItem(`ply.audit.${sessionId}`, JSON.stringify(audits));
      return true;
    } catch {
      return false;
    }
  }

  function isVerified(receipt) {
    return receipt.state === 'solid' && new Set(receipt.families).size >= 2 && !receipt.flag && receipt.invariant === 'pass';
  }

  function renderVerifiedFigure(seconds) {
    if (seconds < 3600) {
      $('verified-value').textContent = seconds > 0 && seconds < 60 ? '<1' : String(Math.floor(seconds / 60));
      $('verified-unit').textContent = 'm';
    } else {
      $('verified-value').textContent = (seconds / 3600).toFixed(1).replace(/\.0$/, '');
      $('verified-unit').textContent = 'h';
    }
    $('verified-figure').title = `${model.formatDuration(seconds)} verified`;
  }

  function inspectReceipt(receipt) {
    const stateName = receipt.flag ? 'records disagree' : ({ solid: 'human evidence', checker: 'unseen human time', outline: 'agent time', off: 'off project' }[receipt.state] || receipt.state);
    $('receipt-inspector-text').textContent = `${model.formatClock(receipt.start)} to ${model.formatClock(receipt.end)}: ${stateName}; ${receipt.families.join(' + ') || 'no evidence family'}.`;
    $('receipt-inspector-rule').textContent = (receipt.rules || []).join(', ') || 'no rule recorded';
    for (const band of $('braid').querySelectorAll('.braid-receipt')) {
      band.classList.toggle('is-selected', Number(band.dataset.start) === receipt.start && Number(band.dataset.end) === receipt.end);
    }
  }

  function renderBraid(session) {
    const svg = $('braid');
    svg.replaceChildren();
    const duration = session.duration_seconds;
    const left = 76;
    const right = 1100;
    const width = right - left;
    const x = seconds => left + (seconds / duration) * width;
    const title = svgNode('title', { id: 'braid-title' }, 'Evidence braid');
    const description = svgNode('desc', { id: 'braid-description' },
      'Human verified time is cobalt, unseen human time is checked, agent time is steel, and contradictions use red. Focus a receipt to inspect it.');
    svg.append(title, description);

    const defs = svgNode('defs');
    const pattern = svgNode('pattern', { id: 'evidence-checker', width: 8, height: 8, patternUnits: 'userSpaceOnUse' });
    pattern.append(
      svgNode('rect', { x: 0, y: 0, width: 4, height: 4, class: 'braid-check-pixel' }),
      svgNode('rect', { x: 4, y: 4, width: 4, height: 4, class: 'braid-check-pixel' }),
    );
    defs.append(pattern);
    svg.append(defs);

    svg.append(
      svgNode('text', { x: 0, y: 64, class: 'braid-lane-label' }, 'you'),
      svgNode('text', { x: 0, y: 112, class: 'braid-lane-label' }, 'agent'),
      svgNode('text', { x: 0, y: 164, class: 'braid-lane-label' }, 'evidence'),
      svgNode('line', { x1: left, y1: 190, x2: right, y2: 190, class: 'braid-axis' }),
    );

    for (const receipt of session.receipts || []) {
      const startX = x(receipt.start);
      const endX = x(receipt.end);
      const segmentWidth = Math.max(1, endX - startX);
      if (receipt.state === 'solid' || receipt.state === 'checker') {
        const points = [];
        const steps = Math.max(2, Math.ceil(segmentWidth / 16));
        for (let index = 0; index <= steps; index += 1) {
          const px = startX + (segmentWidth * index) / steps;
          const py = index % 2 === 0 ? 50 : 72;
          points.push(`${px.toFixed(2)},${py}`);
        }
        const classes = ['braid-human'];
        if (!isVerified(receipt)) classes.push('braid-human--unseen');
        svg.append(svgNode('polyline', { points: points.join(' '), class: classes.join(' ') }));
      }
      if (receipt.state === 'outline') {
        svg.append(svgNode('polyline', {
          points: `${startX},102 ${(startX + endX) / 2},92 ${endX},102`,
          class: 'braid-agent',
        }));
      }
      let bandClass = 'braid-band--off';
      if (receipt.state === 'outline') bandClass = 'braid-band--agent';
      else if (receipt.state === 'checker') bandClass = 'braid-band--checker';
      else if (isVerified(receipt)) bandClass = 'braid-band--solid';
      if (receipt.flag) bandClass = 'braid-band--flag';
      const label = `${model.formatClock(receipt.start)} to ${model.formatClock(receipt.end)}, ${receipt.flag ? 'records disagree' : receipt.state}, ${receipt.families.join(' and ')}`;
      const band = svgNode('rect', {
        x: startX,
        y: 145,
        width: segmentWidth,
        height: 30,
        class: `${bandClass} braid-receipt`,
        tabindex: 0,
        role: 'button',
        'aria-label': label,
      });
      band.dataset.start = String(receipt.start);
      band.dataset.end = String(receipt.end);
      band.append(svgNode('title', {}, label));
      band.addEventListener('pointerenter', () => inspectReceipt(receipt));
      band.addEventListener('focus', () => inspectReceipt(receipt));
      band.addEventListener('click', () => inspectReceipt(receipt));
      band.addEventListener('keydown', event => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          inspectReceipt(receipt);
        }
      });
      svg.append(band);
      if (receipt.flag) {
        svg.append(svgNode('line', { x1: startX, y1: 34, x2: startX, y2: 180, class: 'braid-flag' }));
      }
    }

    (session.cruxes || []).forEach((crux, index) => {
      const cx = x(crux.start);
      const marker = svgNode('rect', { x: cx - 6, y: 121, width: 12, height: 12, class: 'braid-crux' });
      marker.append(svgNode('title', {}, crux.text));
      svg.append(marker);
      if (model.parseRoute(location.hash).advanced) {
        svg.append(svgNode('text', { x: cx + 10, y: 132, class: 'braid-crux-number' }, String(index + 1)));
      }
    });

    const tickStep = duration > 3600 ? 600 : 120;
    for (let seconds = 0; seconds <= duration; seconds += tickStep) {
      const tx = x(seconds);
      const finalTick = seconds === duration;
      svg.append(
        svgNode('line', { x1: tx, y1: 186, x2: tx, y2: 194, class: 'braid-axis' }),
        svgNode('text', { x: finalTick ? tx - 4 : tx + 4, y: 216, class: 'braid-axis-label', 'text-anchor': finalTick ? 'end' : 'start' }, model.formatClock(seconds)),
      );
    }
  }

  function renderReceiptPreview(session, totals) {
    $('receipt-window-count').textContent = `${session.receipts.length} ${session.receipts.length === 1 ? 'receipt' : 'receipts'}`;
    $('receipt-session-id').textContent = session.session_id;
    $('receipt-duration').textContent = `${model.formatDuration(totals.tracked)} tracked`;
    const strip = $('receipt-strip');
    strip.replaceChildren();
    const preview = $('receipt-preview-list');
    preview.replaceChildren();
    for (const receipt of session.receipts) {
      const segment = node('span', receipt.flag ? 'strip--flag' : `strip--${receipt.state === 'solid' ? 'solid' : receipt.state === 'checker' ? 'checker' : receipt.state === 'outline' ? 'agent' : 'off'}`);
      segment.title = `${model.formatClock(receipt.start)}: ${receipt.state}`;
      strip.append(segment);
    }
    for (const receipt of session.receipts.slice(0, 5)) {
      const row = node('div', 'receipt-preview-row');
      const stateName = receipt.flag ? 'flagged' : receipt.state;
      const stateClass = receipt.flag ? 'flag' : receipt.state;
      row.append(
        node('time', '', model.formatClock(receipt.start).slice(3)),
        node('span', 'families', receipt.families.join(' + ')),
        node('span', `receipt-state receipt-state--${stateClass}`, stateName),
      );
      preview.append(row);
    }
  }

  function renderAudits() {
    const list = $('audit-list');
    list.replaceChildren();
    if (!state.audits.length) {
      list.append(node('li', '', 'No local audit requests.'));
      return;
    }
    for (const audit of state.audits) {
      list.append(node('li', '', `${model.formatClock(audit.start)} to ${model.formatClock(audit.end)}, saved locally, not sent`));
    }
  }

  function renderAdvanced(session, totals) {
    $('ledger-tracked').textContent = model.formatDuration(totals.tracked);
    $('ledger-engaged').textContent = model.formatDuration(totals.engaged);
    $('ledger-verified').textContent = model.formatDuration(totals.verified);
    $('ledger-unseen').textContent = model.formatDuration(totals.unseen);
    $('ledger-agent').textContent = model.formatDuration(totals.agent);
    $('ledger-flag').textContent = model.formatDuration(totals.contradictions);
    $('ledger-flag-row').hidden = totals.contradictions === 0;
    $('model-version').textContent = model.MODEL_VERSION;
    $('model-hash').textContent = model.MODEL_VERSION_HASH;
    $('replay-button').disabled = !session.expected_totals;
    $('replay-button').title = session.expected_totals ? 'Compare deterministic totals with the bundled expectation' : 'This import has no expected totals';

    const rows = $('receipt-rows');
    rows.replaceChildren();
    for (const receipt of session.receipts) {
      const row = node('tr');
      row.append(
        node('td', '', model.formatClock(receipt.start)),
        node('td', receipt.flag ? 'state-flag' : `state-${receipt.state}`, receipt.state),
        node('td', '', receipt.families.join(', ')),
        node('td', '', (receipt.rules || []).join(', ') || 'not recorded'),
        node('td', receipt.flag ? 'state-flag' : '', receipt.invariant || 'not recorded'),
      );
      rows.append(row);
    }

    const agreements = new Map();
    for (const receipt of session.receipts) {
      const key = [...new Set(receipt.families)].sort().join(' + ') || 'none';
      const current = agreements.get(key) || { seconds: 0, windows: 0 };
      current.seconds += receipt.end - receipt.start;
      current.windows += 1;
      agreements.set(key, current);
    }
    const families = $('family-list');
    families.replaceChildren();
    for (const [key, value] of [...agreements.entries()].sort()) {
      const row = node('div');
      row.append(node('dt', '', key), node('dd', '', `${model.formatDuration(value.seconds)}, ${value.windows} windows`));
      families.append(row);
    }
    renderAudits();
  }

  function renderLabelSetupPreview(session) {
    const count = Math.ceil(session.duration_seconds / 60);
    $('label-setup-window-count').textContent = `${count} one-minute ${count === 1 ? 'window' : 'windows'}`;
    const grid = $('label-setup-preview-grid');
    grid.replaceChildren();
    const visible = Math.min(count, 60);
    for (let index = 0; index < visible; index += 1) grid.append(node('span', '', `${index + 1}m`));
    if (count > visible) grid.append(node('span', 'label-setup-preview__more', `+${count - visible}`));
  }

  function updateSessionSections() {
    const route = model.parseRoute(location.hash);
    const visible = route.screen === 'session' && !$('session-content').hidden;
    $('session-screen').hidden = !visible;
    for (const section of document.querySelectorAll('[data-session-route]')) section.hidden = !visible;
  }

  function renderSession() {
    const session = state.session;
    if (!session) return;
    const hasReceipts = session.receipts && session.receipts.length > 0;
    $('session-loading').hidden = true;
    $('session-error').hidden = true;
    $('session-empty').hidden = hasReceipts;
    $('session-content').hidden = !hasReceipts;
    updateSessionSections();
    if (!hasReceipts) return;

    const totals = model.totals(session.receipts);
    renderVerifiedFigure(totals.verified);
    $('tracked-value').textContent = model.formatDuration(totals.tracked);
    $('engaged-value').textContent = model.formatDuration(totals.engaged);
    const kind = session.provenance === 'synthetic' ? 'synthetic session' : session.session_id;
    $('session-kind').textContent = session.provenance === 'synthetic' ? 'Synthetic evidence session' : 'Consented D1 evidence session';
    $('session-provenance').textContent = session.provenance === 'synthetic' ? 'synthetic fixture' : 'consented D1';
    $('session-context').textContent = `of ${model.formatDuration(totals.tracked)} tracked, ${kind}`;
    renderBraid(session);
    renderReceiptPreview(session, totals);

    const flagged = session.receipts.find(receipt => receipt.flag);
    $('legend-flag').hidden = !flagged;
    $('contradiction-panel').hidden = !flagged;
    if (flagged) {
      const genericNote = !flagged.note || flagged.note === 'These two records disagree.';
      $('contradiction-text').textContent = genericNote
        ? `Window ${model.formatClock(flagged.start)} to ${model.formatClock(flagged.end)} has contradicting evidence.`
        : flagged.note;
      $('disagree-button').dataset.start = String(flagged.start);
      $('audit-status').textContent = '';
    }

    const cruxes = $('crux-list');
    cruxes.replaceChildren();
    if (!session.cruxes || !session.cruxes.length) {
      cruxes.append(node('li', 'crux-empty', 'No cruxes recorded.'));
    } else {
      for (const crux of session.cruxes) {
        const item = node('li');
        item.append(node('p', '', crux.text));
        cruxes.append(item);
      }
    }
    renderAdvanced(session, totals);
  }

  function setSession(session) {
    model.validateSession(session);
    state.session = session;
    state.audits = safeStorageRead(session.session_id);
    renderLabelSetupPreview(session);
    $('check-status').textContent = 'Local checks only. Nothing is sent.';
    $('issue-list').replaceChildren();
    renderSession();
  }

  function showSessionError(error) {
    $('session-loading').hidden = true;
    $('session-content').hidden = true;
    $('session-empty').hidden = true;
    $('session-error').hidden = false;
    $('session-error-text').textContent = error.message;
    updateSessionSections();
  }

  async function readJsonFile(file) {
    const text = await file.text();
    try {
      return JSON.parse(text);
    } catch {
      throw new Error(`${file.name} is not valid JSON.`);
    }
  }

  async function loadBundledSession() {
    $('session-loading').hidden = false;
    $('session-error').hidden = true;
    $('session-empty').hidden = true;
    $('session-content').hidden = true;
    updateSessionSections();
    try {
      const response = await fetch('../data/synthetic-session.json', { cache: 'no-store' });
      if (!response.ok) throw new Error(`Fixture request returned ${response.status}. Use Import instead.`);
      const session = await response.json();
      setSession(session);
    } catch (error) {
      showSessionError(error);
    }
  }

  function showIssues(messages) {
    const list = $('issue-list');
    list.replaceChildren();
    for (const message of messages) {
      const contradiction = /contradiction|records disagree/i.test(message);
      list.append(node('li', contradiction ? 'issue--flag' : '', message));
    }
  }

  function renderRoute() {
    const route = model.parseRoute(location.hash);
    $('session-states').hidden = route.screen !== 'session';
    updateSessionSections();
    $('label-screen').hidden = route.screen !== 'label';
    $('advanced-toggle').checked = route.advanced;
    $('advanced-view').hidden = !route.advanced;
    for (const link of document.querySelectorAll('[data-route-link]')) {
      if (link.dataset.routeLink === route.screen) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    }
    if (state.session && route.screen === 'session') renderBraid(state.session);
    if (route.screen === 'label' && !state.label.sourceSession && state.session) {
      state.label.sourceSession = state.session;
    }
  }

  function labelProgress() {
    const reviewed = state.label.windows.filter(window => window.reviewed).length;
    const total = state.label.windows.length;
    $('label-progress').textContent = `${reviewed} of ${total} reviewed`;
    $('label-progress-fill').style.transform = `scaleX(${total ? reviewed / total : 0})`;
    $('export-labels').disabled = reviewed !== total;
    if (reviewed !== total) {
      $('label-export-status').textContent = `${total - reviewed} windows remain. Review each window before export.`;
    }
  }

  function updateWindowButtons() {
    for (const button of $('window-index').querySelectorAll('button')) {
      const index = Number(button.dataset.index);
      const window = state.label.windows[index];
      button.dataset.state = window.state;
      if (index === state.label.current) button.setAttribute('aria-current', 'true');
      else button.removeAttribute('aria-current');
      button.setAttribute('aria-label', `Window ${index + 1}, ${model.formatClock(window.start)} to ${model.formatClock(window.end)}, ${window.state}${window.reviewed ? ', reviewed' : ''}`);
    }
  }

  function renderCurrentWindow(seek) {
    const window = state.label.windows[state.label.current];
    if (!window) return;
    $('window-title').textContent = `Window ${state.label.current + 1}`;
    $('window-time').textContent = `${model.formatClock(window.start)} to ${model.formatClock(window.end)}`;
    for (const radio of document.querySelectorAll('input[name="engagement"]')) {
      radio.checked = radio.value === window.state;
    }
    $('struggle-select').value = window.struggle;
    $('struggle-select').disabled = window.state !== 'engaged';
    $('previous-window').disabled = state.label.current === 0;
    $('next-window').textContent = state.label.current === state.label.windows.length - 1 ? 'Save review' : 'Save and next';
    updateWindowButtons();
    if (seek && state.label.recordingAttached) $('label-video').currentTime = window.start;
  }

  function buildWindowIndex() {
    const index = $('window-index');
    index.replaceChildren();
    state.label.windows.forEach((window, windowIndex) => {
      const button = node('button', 'window-button', `${Math.floor(window.start / 60) + 1}m`);
      button.type = 'button';
      button.dataset.index = String(windowIndex);
      button.addEventListener('click', () => {
        state.label.current = windowIndex;
        renderCurrentWindow(true);
      });
      index.append(button);
    });
  }

  function markLabelDirty() {
    state.label.exported = false;
    $('second-pass').disabled = true;
  }

  function saveCurrentWindow(reviewed) {
    const window = state.label.windows[state.label.current];
    const selected = document.querySelector('input[name="engagement"]:checked');
    window.state = selected ? selected.value : 'unseen';
    window.struggle = window.state === 'engaged' ? $('struggle-select').value : '';
    if (reviewed) window.reviewed = true;
    markLabelDirty();
    updateWindowButtons();
    labelProgress();
  }

  function setupRecording(file) {
    if (file) {
      if (state.label.recordingUrl) URL.revokeObjectURL(state.label.recordingUrl);
      state.label.recordingUrl = URL.createObjectURL(file);
      state.label.recordingAttached = true;
      $('label-video').src = state.label.recordingUrl;
    }
    $('label-video').hidden = !state.label.recordingAttached;
    $('recording-empty').hidden = state.label.recordingAttached;
  }

  function showLabelError(message) {
    $('label-loading').hidden = true;
    $('label-workspace').hidden = true;
    $('label-setup').hidden = false;
    $('label-error').hidden = false;
    $('label-error-text').textContent = message;
  }

  async function startLabeling(event) {
    event.preventDefault();
    const annotator = $('annotator-name').value.trim();
    if (!annotator) {
      $('annotator-name').setAttribute('aria-invalid', 'true');
      $('annotator-name').focus();
      return;
    }
    $('annotator-name').removeAttribute('aria-invalid');
    $('label-error').hidden = true;
    $('label-loading').hidden = false;
    $('label-setup').hidden = true;
    try {
      const sessionFile = $('label-session-file').files[0];
      const source = sessionFile ? await readJsonFile(sessionFile) : (state.label.sourceSession || state.session);
      if (!source) throw new Error('Choose a session JSON file first.');
      model.validateSession(source);
      const recordingFile = $('label-recording-file').files[0];
      if (source.provenance === 'consented_d1' && !recordingFile && !state.label.recordingAttached) {
        throw new Error('A local recording is required for a consented D1 export.');
      }
      setupRecording(recordingFile);
      const blindSource = { ...source, annotations: (source.annotations || []).filter(item => item.annotator === annotator) };
      state.label.sourceSession = source;
      state.label.session = blindSource;
      state.label.annotator = annotator;
      state.label.windows = model.annotationWindows(blindSource, annotator).map(window => ({ ...window, reviewed: false }));
      state.label.current = 0;
      state.label.exported = false;
      $('second-pass').disabled = true;
      $('label-provenance').textContent = `${source.session_id}, ${source.provenance}`;
      buildWindowIndex();
      renderCurrentWindow(false);
      labelProgress();
      $('label-loading').hidden = true;
      $('label-workspace').hidden = false;
    } catch (error) {
      showLabelError(error.message);
    }
  }

  function exportLabels() {
    saveCurrentWindow(false);
    if (state.label.windows.some(window => !window.reviewed)) {
      labelProgress();
      return;
    }
    const exported = model.annotationDocument(state.label.session, state.label.annotator, state.label.windows);
    const blob = new Blob([`${JSON.stringify(exported, null, 2)}\n`], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const link = node('a');
    link.href = url;
    const safeName = state.label.annotator.replace(/[^a-z0-9_-]+/gi, '_');
    link.download = `${state.label.session.session_id}.${safeName}.labels.json`;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 0);
    state.label.exported = true;
    $('second-pass').disabled = false;
    $('label-export-status').textContent = 'Label sidecar downloaded. Nothing was sent.';
  }

  function prepareSecondPass() {
    if (!state.label.exported) return;
    state.label.sourceSession = { ...state.label.sourceSession, annotations: [] };
    state.label.session = null;
    state.label.annotator = '';
    state.label.windows = [];
    state.label.current = 0;
    state.label.exported = false;
    $('annotator-name').value = '';
    $('label-session-file').value = '';
    $('label-recording-file').value = '';
    $('second-pass').disabled = true;
    $('label-workspace').hidden = true;
    $('label-setup').hidden = false;
    $('annotator-name').focus();
  }

  $('preferences-toggle').addEventListener('click', () => {
    const open = $('preferences-panel').hidden;
    $('preferences-panel').hidden = !open;
    $('preferences-toggle').setAttribute('aria-expanded', String(open));
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !$('preferences-panel').hidden) {
      $('preferences-panel').hidden = true;
      $('preferences-toggle').setAttribute('aria-expanded', 'false');
      $('preferences-toggle').focus();
    }
  });
  $('advanced-toggle').addEventListener('change', () => {
    location.hash = $('advanced-toggle').checked ? 'session?view=advanced' : 'session';
  });
  for (const link of document.querySelectorAll('[data-advanced-link]')) {
    link.addEventListener('click', event => {
      event.preventDefault();
      location.hash = 'session?view=advanced';
    });
  }
  for (const trigger of document.querySelectorAll('[data-import-trigger]')) {
    trigger.addEventListener('click', () => $('session-import').click());
  }
  $('session-import').addEventListener('change', async event => {
    const file = event.target.files[0];
    if (!file) return;
    try {
      setSession(await readJsonFile(file));
      location.hash = 'session';
    } catch (error) {
      showSessionError(error);
    } finally {
      event.target.value = '';
    }
  });
  $('session-retry').addEventListener('click', loadBundledSession);
  $('replay-button').addEventListener('click', () => {
    if (!state.session || !state.session.expected_totals) return;
    const result = model.replayReceipts(state.session.receipts, state.session.expected_totals);
    $('check-status').textContent = result.ok ? 'Replay matches the fixture totals.' : `Replay found ${result.differences.length} differences.`;
    showIssues(result.differences);
  });
  $('verify-button').addEventListener('click', () => {
    if (!state.session) return;
    const result = model.verifyEvidence(state.session.receipts);
    $('check-status').textContent = result.ok ? 'Local evidence checks passed.' : `Local evidence checks found ${result.issues.length} ${result.issues.length === 1 ? 'issue' : 'issues'}.`;
    showIssues(result.issues);
  });
  $('disagree-button').addEventListener('click', () => {
    if (!state.session) return;
    const receipt = state.session.receipts.find(item => item.flag);
    if (!receipt) return;
    const request = model.buildAuditRequest(receipt);
    if (state.audits.some(item => item.id === request.id)) {
      $('audit-status').textContent = 'This request already exists locally. Nothing was sent.';
      return;
    }
    state.audits.push(request);
    const persisted = safeStorageWrite(state.session.session_id, state.audits);
    $('audit-status').textContent = persisted ? 'Audit request saved locally. Nothing was sent.' : 'Audit request added for this page only. Nothing was sent.';
    renderAudits();
  });

  $('label-setup').addEventListener('submit', startLabeling);
  for (const radio of document.querySelectorAll('input[name="engagement"]')) {
    radio.addEventListener('change', () => saveCurrentWindow(true));
  }
  $('struggle-select').addEventListener('change', () => saveCurrentWindow(true));
  $('previous-window').addEventListener('click', () => {
    saveCurrentWindow(false);
    state.label.current = Math.max(0, state.label.current - 1);
    renderCurrentWindow(true);
  });
  $('next-window').addEventListener('click', () => {
    saveCurrentWindow(true);
    state.label.current = Math.min(state.label.windows.length - 1, state.label.current + 1);
    renderCurrentWindow(true);
  });
  $('export-labels').addEventListener('click', exportLabels);
  $('second-pass').addEventListener('click', prepareSecondPass);
  window.addEventListener('hashchange', renderRoute);
  window.addEventListener('beforeunload', () => {
    if (state.label.recordingUrl) URL.revokeObjectURL(state.label.recordingUrl);
  });

  renderRoute();
  loadBundledSession();
}());
