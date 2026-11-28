// SPDX-License-Identifier: AGPL-3.0-only
(function reviewApplication() {
  'use strict';

  const model = window.PlyReviewModel;
  const byId = id => document.getElementById(id);
  const ui = {
    connectionForm: byId('connection-form'), baseUrl: byId('base-url'), token: byId('bearer-token'),
    connect: byId('connect'), disconnect: byId('disconnect'), connectionStatus: byId('connection-status'),
    workspace: byId('workspace'), workspaceError: byId('workspace-error'), workspaceErrorText: byId('workspace-error-text'),
    accountHandle: byId('account-handle'), accountRole: byId('account-role'), auditCount: byId('audit-count'),
    refresh: byId('refresh-audits'), listLoading: byId('list-loading'), listError: byId('list-error'),
    listErrorText: byId('list-error-text'), listEmpty: byId('list-empty'), auditList: byId('audit-list'),
    createForm: byId('create-form'), createReason: byId('create-reason'), claimedHours: byId('claimed-hours'),
    uncertainSegments: byId('uncertain-segments'), createSubmit: byId('create-submit'), createStatus: byId('create-status'),
    detailEmpty: byId('detail-empty'), detailLoading: byId('detail-loading'), detailError: byId('detail-error'),
    detailErrorText: byId('detail-error-text'), detailContent: byId('detail-content'), detailTitle: byId('detail-title'),
    detailAccount: byId('detail-account'), detailStatus: byId('detail-status'), detailReason: byId('detail-reason'),
    selectionLedger: byId('selection-ledger'), selectionEmpty: byId('selection-empty'),
    eventList: byId('event-list'), eventsEmpty: byId('events-empty'),
    openingForm: byId('opening-form'), openingFile: byId('opening-file'), openingSubmit: byId('opening-submit'),
    openingStatus: byId('opening-status'), decisionForm: byId('decision-form'), decisionReason: byId('decision-reason'),
    declineSegment: byId('decline-segment'), declineOpening: byId('decline-opening'),
    decisionSubmit: byId('decision-submit'), decisionStatus: byId('decision-status'),
  };

  const state = {
    baseUrl: '', token: '', me: null, audits: [], detail: null, selectedId: null,
    detailRequest: 0, listRequest: 0,
  };

  function exposedError(message) {
    const error = new Error(message);
    error.expose = true;
    return error;
  }

  function setStatus(element, message, kind) {
    element.textContent = message || '';
    if (kind) element.dataset.kind = kind;
    else delete element.dataset.kind;
  }

  function apiError(status, payload) {
    const candidate = payload && typeof payload === 'object' && !Array.isArray(payload)
      ? payload.error || payload.message
      : null;
    const error = new Error('The server could not complete the request.');
    error.status = status;
    error.expose = true;
    error.safeMessage = typeof candidate === 'string' && candidate.trim()
      ? candidate
      : 'The server could not complete the request.';
    return error;
  }

  async function request(path, options = {}) {
    const token = options.token || state.token;
    if (!state.baseUrl || !token) throw exposedError('Connect to the audit service first.');
    const headers = { Accept: 'application/json', Authorization: `Bearer ${token}` };
    const init = {
      method: options.method || 'GET', headers, credentials: 'omit', cache: 'no-store',
      redirect: 'error', referrerPolicy: 'no-referrer',
    };
    if (options.body !== undefined) {
      headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(options.body);
    }
    const response = await fetch(`${state.baseUrl}${path}`, init);
    const text = await response.text();
    let payload = null;
    if (text) {
      try { payload = JSON.parse(text); }
      catch {
        if (response.ok) throw exposedError('The service returned malformed JSON.');
      }
    }
    if (!response.ok) throw apiError(response.status, payload);
    return payload;
  }

  function setConnected(connected) {
    ui.disconnect.hidden = !connected;
    ui.connect.disabled = connected;
    ui.baseUrl.readOnly = connected;
    ui.token.disabled = connected;
    ui.workspace.hidden = !connected;
    ui.workspaceError.hidden = true;
  }

  function clearRenderedData() {
    state.me = null;
    state.audits = [];
    state.detail = null;
    state.selectedId = null;
    state.detailRequest += 1;
    state.listRequest += 1;
    ui.auditList.replaceChildren();
    ui.eventList.replaceChildren();
    ui.selectionLedger.replaceChildren();
    ui.detailContent.hidden = true;
    ui.detailLoading.hidden = true;
    ui.detailError.hidden = true;
    ui.detailEmpty.hidden = false;
    ui.listLoading.hidden = true;
    ui.listError.hidden = true;
    ui.listEmpty.hidden = true;
    ui.auditCount.textContent = '0';
    setStatus(ui.createStatus, '');
    setStatus(ui.openingStatus, '');
    setStatus(ui.decisionStatus, '');
  }

  function disconnect() {
    state.baseUrl = '';
    state.token = '';
    ui.token.value = '';
    setConnected(false);
    clearRenderedData();
    setStatus(ui.connectionStatus, 'Disconnected. The bearer token has been cleared.');
  }

  function statusClass(element, status) {
    element.classList.remove('audit-status--passed', 'audit-status--failed');
    if (status === 'passed') element.classList.add('audit-status--passed');
    if (status === 'failed') element.classList.add('audit-status--failed');
  }

  function renderAccount() {
    ui.accountHandle.textContent = model.safeText(state.me.handle || state.me.account_id, 'Unknown account');
    ui.accountRole.textContent = state.me.reviewer ? 'Reviewer, server assigned' : 'Owner';
  }

  function renderAuditList() {
    ui.auditList.replaceChildren();
    ui.auditCount.textContent = String(state.audits.length);
    ui.listEmpty.hidden = state.audits.length !== 0;
    for (const audit of state.audits) {
      if (!audit || typeof audit.id !== 'string') continue;
      const item = document.createElement('li');
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'audit-select';
      button.setAttribute('aria-current', String(audit.id === state.selectedId));
      button.addEventListener('click', () => selectAudit(audit.id));

      const id = document.createElement('span');
      id.className = 'audit-select__id';
      id.textContent = model.safeText(audit.id, 'Unknown audit');
      const status = document.createElement('span');
      status.className = 'audit-status';
      status.textContent = model.safeText(audit.status, 'unknown');
      statusClass(status, audit.status);
      const reason = document.createElement('span');
      reason.className = 'audit-select__reason';
      reason.textContent = model.safeText(audit.reason, 'No reason supplied');
      button.append(id, status, reason);
      item.append(button);
      ui.auditList.append(item);
    }
  }

  function setListState(loading) {
    ui.listLoading.hidden = !loading;
    if (loading) {
      ui.listError.hidden = true;
      ui.listEmpty.hidden = true;
    }
  }

  async function refreshAudits(preferredId) {
    const requestId = ++state.listRequest;
    setListState(true);
    ui.refresh.disabled = true;
    try {
      const payload = await request('/v1/audits');
      if (requestId !== state.listRequest) return null;
      if (!payload || !Array.isArray(payload.audits)) throw exposedError('The service returned an invalid audit list.');
      state.audits = payload.audits;
      const wanted = preferredId || state.selectedId;
      const selected = state.audits.find(audit => audit && audit.id === wanted) || state.audits[0];
      state.selectedId = selected && typeof selected.id === 'string' ? selected.id : null;
      renderAuditList();
      if (state.selectedId) await selectAudit(state.selectedId);
      else {
        state.detailRequest += 1;
        state.detail = null;
        ui.detailContent.hidden = true;
        ui.detailLoading.hidden = true;
        ui.detailError.hidden = true;
        ui.detailEmpty.hidden = false;
      }
      return selected || null;
    } catch (error) {
      if (requestId !== state.listRequest) return null;
      ui.auditList.replaceChildren();
      ui.auditCount.textContent = '0';
      ui.listEmpty.hidden = true;
      ui.listError.hidden = false;
      ui.listErrorText.textContent = model.formatError(error);
      return null;
    } finally {
      if (requestId === state.listRequest) {
        setListState(false);
        ui.refresh.disabled = false;
      }
    }
  }

  function appendSummaryRows(container, rows) {
    container.replaceChildren();
    for (const row of rows) {
      const wrapper = document.createElement('div');
      const term = document.createElement('dt');
      const value = document.createElement('dd');
      term.textContent = row.label;
      value.textContent = row.value;
      wrapper.append(term, value);
      container.append(wrapper);
    }
  }

  function renderEvents(events) {
    ui.eventList.replaceChildren();
    const safeEvents = Array.isArray(events) ? events : [];
    ui.eventsEmpty.hidden = safeEvents.length !== 0;
    for (const event of safeEvents) {
      const item = document.createElement('li');
      const summary = document.createElement('p');
      summary.className = 'event-summary';
      const rows = model.summarizeSelection(event);
      if (rows.length === 0) summary.textContent = 'Event metadata withheld';
      else {
        rows.forEach((row, index) => {
          if (index) summary.append(document.createTextNode(' / '));
          const label = document.createElement('span');
          label.textContent = `${row.label}: `;
          summary.append(label, document.createTextNode(row.value));
        });
      }
      item.append(summary);
      ui.eventList.append(item);
    }
  }

  function renderDetail() {
    const detail = state.detail;
    ui.detailContent.hidden = false;
    ui.detailEmpty.hidden = true;
    ui.detailError.hidden = true;
    ui.detailLoading.hidden = true;
    ui.detailTitle.textContent = model.safeText(detail.id, 'Audit detail');
    ui.detailAccount.textContent = `Account: ${model.safeText(detail.account_id, 'unknown')}`;
    ui.detailStatus.textContent = model.safeText(detail.status, 'unknown');
    statusClass(ui.detailStatus, detail.status);
    ui.detailReason.textContent = model.safeText(detail.reason, 'No reason supplied');
    const rows = model.summarizeSelection(detail.selection);
    appendSummaryRows(ui.selectionLedger, rows);
    ui.selectionEmpty.hidden = rows.length !== 0;
    renderEvents(detail.events);
    ui.openingForm.hidden = detail.account_id !== state.me.account_id;
    ui.decisionForm.hidden = state.me.reviewer !== true;
    ui.declineSegment.replaceChildren();
    const requests = detail.selection && Array.isArray(detail.selection.requests) ? detail.selection.requests : [];
    for (const item of requests) {
      if (!item || !item.request || typeof item.request.segment_id !== 'string') continue;
      const option = document.createElement('option');
      option.value = item.request.segment_id;
      option.textContent = item.request.segment_id;
      ui.declineSegment.append(option);
    }
    ui.declineOpening.disabled = requests.length === 0 || detail.status !== 'open';
    ui.decisionSubmit.disabled = detail.status !== 'open';
    setStatus(ui.openingStatus, '');
    setStatus(ui.decisionStatus, '');
    ui.openingFile.value = '';
  }

  async function selectAudit(id) {
    if (typeof id !== 'string' || !id) return;
    const requestId = ++state.detailRequest;
    state.selectedId = id;
    renderAuditList();
    ui.detailEmpty.hidden = true;
    ui.detailError.hidden = true;
    ui.detailContent.hidden = true;
    ui.detailLoading.hidden = false;
    try {
      const detail = await request(`/v1/audits/${encodeURIComponent(id)}`);
      if (requestId !== state.detailRequest) return;
      if (!detail || typeof detail.id !== 'string' || typeof detail.account_id !== 'string') {
        throw exposedError('The service returned invalid audit detail.');
      }
      state.detail = detail;
      renderDetail();
    } catch (error) {
      if (requestId !== state.detailRequest) return;
      state.detail = null;
      ui.detailLoading.hidden = true;
      ui.detailContent.hidden = true;
      ui.detailError.hidden = false;
      ui.detailErrorText.textContent = model.formatError(error);
    }
  }

  async function connect(event) {
    event.preventDefault();
    setStatus(ui.connectionStatus, 'Verifying account with the service.');
    ui.connect.disabled = true;
    try {
      state.baseUrl = model.validateBaseUrl(ui.baseUrl.value);
      state.token = ui.token.value;
      if (!state.token) throw exposedError('Enter a bearer token.');
      const me = await request('/v1/me');
      if (!me || typeof me.account_id !== 'string' || typeof me.reviewer !== 'boolean') {
        throw exposedError('The service returned an invalid account identity.');
      }
      state.me = me;
      setConnected(true);
      renderAccount();
      setStatus(ui.connectionStatus, 'Connected. Roles and audit scope come from the service.');
      await refreshAudits();
    } catch (error) {
      state.token = '';
      state.baseUrl = '';
      state.me = null;
      setConnected(false);
      clearRenderedData();
      ui.workspaceError.hidden = false;
      ui.workspaceErrorText.textContent = model.formatError(error);
      setStatus(ui.connectionStatus, model.formatError(error), 'error');
    } finally {
      ui.connect.disabled = Boolean(state.me);
    }
  }

  function uncertainSegmentIds() {
    return ui.uncertainSegments.value.split(/[\n,]/).map(value => value.trim()).filter(Boolean);
  }

  async function createAudit(event) {
    event.preventDefault();
    ui.createSubmit.disabled = true;
    setStatus(ui.createStatus, 'Creating audit with the service.');
    try {
      const body = model.validateAuditCreation({
        reason: ui.createReason.value,
        claimed_hours: Number(ui.claimedHours.value),
        uncertain_segments: uncertainSegmentIds(),
      });
      const created = await request('/v1/audits', { method: 'POST', body });
      setStatus(ui.createStatus, 'Audit created by the service.');
      ui.createForm.reset();
      const preferredId = created && typeof created.id === 'string'
        ? created.id
        : created && created.audit && typeof created.audit.id === 'string' ? created.audit.id : null;
      await refreshAudits(preferredId);
    } catch (error) {
      setStatus(ui.createStatus, model.formatError(error), 'error');
    } finally {
      ui.createSubmit.disabled = false;
    }
  }

  async function submitOpening(event) {
    event.preventDefault();
    if (!state.detail) return;
    ui.openingSubmit.disabled = true;
    setStatus(ui.openingStatus, 'Reading and validating the CLI opening.');
    try {
      const file = ui.openingFile.files && ui.openingFile.files[0];
      if (!file) throw exposedError('Choose a CLI-generated opening JSON file.');
      let parsed;
      try { parsed = JSON.parse(await file.text()); }
      catch { throw exposedError('The selected file is not valid JSON.'); }
      const body = model.validateOpening(parsed);
      setStatus(ui.openingStatus, 'Sending the opening to the service.');
      await request(`/v1/audits/${encodeURIComponent(state.detail.id)}/open`, { method: 'POST', body });
      setStatus(ui.openingStatus, 'Opening accepted by the service.');
      const id = state.detail.id;
      await selectAudit(id);
      setStatus(ui.openingStatus, 'Opening accepted by the service.');
    } catch (error) {
      setStatus(ui.openingStatus, model.formatError(error), 'error');
    } finally {
      ui.openingSubmit.disabled = false;
    }
  }

  async function declineOpening() {
    if (!state.detail) return;
    ui.declineOpening.disabled = true;
    setStatus(ui.openingStatus, 'Recording the decline with the service.');
    try {
      const segmentId = ui.declineSegment.value;
      if (!segmentId) throw exposedError('Choose a requested segment to decline.');
      await request(`/v1/audits/${encodeURIComponent(state.detail.id)}/open`, {
        method: 'POST',
        body: { segment_id: segmentId, declined: true },
      });
      const id = state.detail.id;
      await selectAudit(id);
      setStatus(ui.openingStatus, 'Decline recorded by the service. The segment remains unverified.');
    } catch (error) {
      setStatus(ui.openingStatus, model.formatError(error), 'error');
    } finally {
      ui.declineOpening.disabled = false;
    }
  }

  async function submitDecision(event) {
    event.preventDefault();
    if (!state.detail) return;
    ui.decisionSubmit.disabled = true;
    setStatus(ui.decisionStatus, 'Submitting the reviewer decision.');
    try {
      const selected = ui.decisionForm.querySelector('input[name="outcome"]:checked');
      const body = model.validateDecision({ outcome: selected && selected.value, reason: ui.decisionReason.value });
      await request(`/v1/audits/${encodeURIComponent(state.detail.id)}/decision`, { method: 'POST', body });
      setStatus(ui.decisionStatus, 'Decision recorded by the service.');
      ui.decisionForm.reset();
      const id = state.detail.id;
      await refreshAudits(id);
      setStatus(ui.decisionStatus, 'Decision recorded by the service.');
    } catch (error) {
      setStatus(ui.decisionStatus, model.formatError(error), 'error');
    } finally {
      ui.decisionSubmit.disabled = false;
    }
  }

  ui.connectionForm.addEventListener('submit', connect);
  ui.disconnect.addEventListener('click', disconnect);
  ui.refresh.addEventListener('click', () => refreshAudits());
  ui.createForm.addEventListener('submit', createAudit);
  ui.openingForm.addEventListener('submit', submitOpening);
  ui.declineOpening.addEventListener('click', declineOpening);
  ui.decisionForm.addEventListener('submit', submitDecision);
}());
