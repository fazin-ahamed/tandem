// SPDX-License-Identifier: AGPL-3.0-only
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const fsp = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const puppeteer = require(process.env.PLY_PUPPETEER || 'puppeteer-core');

const root = path.resolve(__dirname, '..');
const binary = path.join(root, 'ply', 'target', 'debug', 'ply');
const api = process.env.PLY_API_URL || 'http://127.0.0.1:18987';
const pageUrl = process.env.PLY_REVIEW_URL || 'http://127.0.0.1:8765/web/review.html';

async function request(method, route, token, body) {
  const headers = { 'content-type': 'application/json' };
  if (token) headers.authorization = `Bearer ${token}`;
  if (route === '/v1/accounts') headers['x-ply-bootstrap'] = 'synthetic-bootstrap-token-32-characters';
  if (route === '/v1/admin/reviewers') headers['x-ply-admin'] = 'synthetic-administrator-token-32-characters';
  const response = await fetch(`${api}${route}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const payload = await response.json();
  if (!response.ok) throw new Error(`${method} ${route}: ${response.status} ${JSON.stringify(payload)}`);
  return payload;
}

async function account(handle, reviewer) {
  const result = await request('POST', reviewer ? '/v1/admin/reviewers' : '/v1/accounts', null, { handle });
  return { id: result.account.account_id, token: result.account_token };
}

async function connect(page, base, token) {
  await page.locator('#base-url').fill(base);
  await page.locator('#bearer-token').fill(token);
  await page.locator('#connect').click();
}

test('review UI performs real owner and reviewer workflows', { timeout: 120000 }, async t => {
  if (!process.env.CHROME_PATH) throw new Error('Set CHROME_PATH to a Chrome or Chromium executable.');
  const temporary = await fsp.mkdtemp(path.join(os.tmpdir(), 'ply-review-browser-'));
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: true });
  t.after(async () => {
    await browser.close();
    await fsp.rm(temporary, { recursive: true, force: true });
  });
  const suffix = Date.now().toString();
  const owner = await account(`owner-${suffix}`, false);
  const reviewer = await account(`reviewer-${suffix}`, true);
  const devicePath = path.join(temporary, 'device.json');
  execFileSync(binary, ['keygen', 'browser-device', devicePath]);
  const device = JSON.parse(await fsp.readFile(devicePath, 'utf8'));
  const start = Math.floor(Date.now() / 1000) - 120;
  const batch = {
    schema_version: 1,
    account_id: owner.id,
    device_id: 'browser-laptop',
    key_id: device.key_id,
    signature_algorithm: 'ed25519',
    sequence: 1,
    previous_receipt_hash: null,
    client_start: start,
    client_end: start + 60,
    previous_server_nonce: null,
    segment_roots: {},
    windows: [{
      start,
      end: start + 60,
      project: 'browser/project',
      origin: 'human',
      origin_spans: [{ start, end: start + 60, origin: 'human' }],
      counts: { keyboard_events: 12, typed_chars: 10, diff_added: 2, workspace_writes: 1 },
      flags: { editor_foreground: true, work_foreground: true, same_task_cluster: true, timestamps_monotonic: true, pointer_coupled: true, clock_skew_bound: true },
      error_hash: null,
      commit: null,
      families: ['os_input', 'buffer_delta', 'process'],
    }],
    payload_root: '00'.repeat(32),
    signature: '',
  };
  const unsignedPath = path.join(temporary, 'unsigned.json');
  const signedPath = path.join(temporary, 'signed.json');
  await fsp.writeFile(unsignedPath, JSON.stringify(batch));
  execFileSync(binary, ['sign-batch', unsignedPath, devicePath, signedPath]);
  const signed = JSON.parse(await fsp.readFile(signedPath, 'utf8'));
  await request('POST', '/v1/devices', owner.token, {
    device_id: 'browser-laptop', key_id: device.key_id,
    public_key_hex: device.public_key_hex, trust_tier: 'software',
  });
  await request('POST', '/v1/batches', owner.token, signed);

  const page = await browser.newPage();
  const errors = [];
  const external = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    if (!request.url().startsWith(api) && !request.url().startsWith(pageUrl) && !request.url().startsWith('http://127.0.0.1:8765') && !request.url().startsWith('blob:') && !request.url().startsWith('data:')) external.push(request.url());
  });
  await page.setViewport({ width: 1280, height: 800 });
  await page.goto(pageUrl, { waitUntil: 'networkidle0' });
  await connect(page, api, owner.token);
  await page.waitForSelector('#workspace:not([hidden])');
  await page.locator('#create-reason').fill('Browser synthetic audit');
  await page.locator('#claimed-hours').fill('1.5');
  await page.locator('#uncertain-segments').fill('0-600');
  await page.locator('#create-submit').click();
  await page.waitForFunction(() => {
    const text = document.getElementById('create-status').textContent;
    return text === 'Audit created by the service.' || text.startsWith('HTTP ');
  }, { timeout: 15000 });
  await page.waitForSelector('#detail-content:not([hidden])', { timeout: 15000 });
  await page.waitForFunction(() => document.getElementById('decline-segment').options.length > 0);
  await page.locator('#decline-opening').click();
  await page.waitForFunction(() => document.getElementById('opening-status').textContent.includes('remains unverified'));

  await page.locator('#disconnect').click();
  await page.evaluate(() => scrollTo(0, 0));
  await connect(page, api, reviewer.token);
  await page.waitForSelector('#detail-content:not([hidden])', { timeout: 15000 });
  await page.waitForSelector('#decision-form:not([hidden])');
  await page.locator('input[name="outcome"][value="passed"]').click();
  await page.locator('#decision-reason').fill('Synthetic decline recorded correctly');
  await page.locator('#decision-submit').click();
  await page.waitForFunction(() => document.getElementById('decision-status').textContent.includes('Decision recorded'));
  await page.waitForFunction(() => document.getElementById('detail-loading').hidden && document.getElementById('detail-status').textContent === 'passed');
  await page.screenshot({ path: path.join(root, '.hallmark', 'shots', 'review-browser.png'), fullPage: true });

  for (const width of [390, 1280]) {
    await page.setViewport({ width, height: 800 });
    const dimensions = await page.evaluate(() => ({ viewport: innerWidth, document: document.documentElement.scrollWidth, body: document.body.scrollWidth }));
    assert.ok(dimensions.document <= dimensions.viewport, `document overflow: ${JSON.stringify(dimensions)}`);
    assert.ok(dimensions.body <= dimensions.viewport, `body overflow: ${JSON.stringify(dimensions)}`);
  }

  await page.locator('#disconnect').click();
  await page.evaluate(() => scrollTo(0, 0));
  await connect(page, api, 'invalid-token-that-is-long-enough-to-check');
  await page.waitForSelector('#workspace-error:not([hidden])');
  assert.match(await page.locator('#workspace-error-text').map(element => element.textContent).wait(), /HTTP 403/);
  assert.deepEqual(errors, []);
  assert.deepEqual(external, []);
});
