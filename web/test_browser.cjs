// SPDX-License-Identifier: AGPL-3.0-only
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const fsp = require('node:fs/promises');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const puppeteer = require(process.env.PLY_PUPPETEER || 'puppeteer-core');

const root = path.resolve(__dirname, '..');
const sample = JSON.parse(fs.readFileSync(path.join(root, 'data', 'synthetic-session.json'), 'utf8'));
const mime = {
  '.css': 'text/css', '.html': 'text/html', '.js': 'text/javascript',
  '.json': 'application/json', '.md': 'text/plain', '.svg': 'image/svg+xml',
  '.woff2': 'font/woff2', '.png': 'image/png',
};

function serveRepository() {
  const server = http.createServer((request, response) => {
    const pathname = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
    let file = path.resolve(root, `.${pathname}`);
    if (file !== root && !file.startsWith(`${root}${path.sep}`)) {
      response.writeHead(403).end('Forbidden');
      return;
    }
    if (pathname.endsWith('/')) file = path.join(file, 'index.html');
    fs.stat(file, (error, stat) => {
      if (error || !stat.isFile()) {
        response.writeHead(404).end('Not found');
        return;
      }
      response.writeHead(200, { 'content-type': mime[path.extname(file)] || 'application/octet-stream' });
      fs.createReadStream(file).pipe(response);
    });
  });
  return new Promise(resolve => {
    server.listen(0, '127.0.0.1', () => resolve({ server, origin: `http://127.0.0.1:${server.address().port}` }));
  });
}

async function completeAnnotationPass(page, annotator, downloadDirectory) {
  await page.locator('#annotator-name').fill(annotator);
  await page.locator('#label-setup button[type="submit"]').click();
  await page.waitForSelector('#label-workspace:not([hidden])');
  for (let index = 0; index < 12; index += 1) {
    await page.locator('input[name="engagement"][value="engaged"]').click();
    await page.select('#struggle-select', 'S1');
    await page.locator('#next-window').click();
  }
  await page.waitForSelector('#export-labels:not([disabled])');
  const safeName = annotator.replace(/[^a-z0-9_-]+/gi, '_');
  const target = path.join(downloadDirectory, `synthetic-session.${safeName}.labels.json`);
  await page.locator('#export-labels').click();
  let exported;
  const deadline = Date.now() + 5000;
  while (Date.now() < deadline) {
    try {
      exported = JSON.parse(await fsp.readFile(target, 'utf8'));
      break;
    } catch (error) {
      if (error.code !== 'ENOENT' && !(error instanceof SyntaxError)) throw error;
      await new Promise(resolve => setTimeout(resolve, 50));
    }
  }
  if (!exported) throw new Error(`Download did not appear at ${target}`);
  assert.equal(exported.annotations.length, 1);
  assert.equal(exported.annotations[0].annotator, annotator);
  assert.equal(exported.annotations[0].windows.length, 12);
  assert.ok(exported.annotations[0].windows.every(window => window.state === 'engaged' && window.struggle === 'S1'));
  for (const key of ['heartbeats', 'kairos_events', 'receipts', 'cruxes', 'expected_totals', 'audit_log']) {
    assert.equal(key in exported, false, key);
  }
  return exported;
}

test('served session and two blind annotation passes work end to end', { timeout: 120000 }, async t => {
  if (!process.env.CHROME_PATH) throw new Error('Set CHROME_PATH to a Chrome or Chromium executable.');
  const temporary = await fsp.mkdtemp(path.join(os.tmpdir(), 'ply-browser-'));
  const downloads = path.join(temporary, 'downloads');
  await fsp.mkdir(downloads);
  const { server, origin } = await serveRepository();
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME_PATH, headless: true });
  t.after(async () => {
    await browser.close();
    await new Promise(resolve => server.close(resolve));
    await fsp.rm(temporary, { recursive: true, force: true });
  });
  const page = await browser.newPage();
  const errors = [];
  const external = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    if (!request.url().startsWith(origin) && !request.url().startsWith('blob:') && !request.url().startsWith('data:')) external.push(request.url());
  });
  const cdp = await page.createCDPSession();
  await cdp.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: downloads });
  await page.setViewport({ width: 1280, height: 800 });
  await page.goto(`${origin}/web/`, { waitUntil: 'domcontentloaded' });
  await page.waitForSelector('#session-content:not([hidden])');
  assert.equal(await page.locator('#verified-value').map(element => element.textContent).wait(), '5');
  assert.equal(await page.locator('#tracked-value').map(element => element.textContent).wait(), '12m');
  assert.equal(await page.locator('#engaged-value').map(element => element.textContent).wait(), '9m');
  assert.match(await page.locator('#contradiction-text').map(element => element.textContent).wait(), /00:02:00 to 00:03:00/);
  assert.doesNotMatch(await page.locator('#contradiction-text').map(element => element.textContent).wait(), /These two records disagree/);
  assert.equal(await page.$eval('#braid .braid-axis-label:last-of-type', element => element.getAttribute('text-anchor')), 'end');
  await page.evaluate(() => document.fonts.ready);
  assert.equal(await page.evaluate(() => document.fonts.check('16px "SUSE"')), true);
  assert.equal(await page.evaluate(() => document.fonts.check('11px "JetBrains Mono"')), true);

  await page.focus('#preferences-toggle');
  await page.keyboard.press('Enter');
  assert.equal(await page.locator('#preferences-toggle').map(element => element.getAttribute('aria-expanded')).wait(), 'true');
  await page.focus('#advanced-toggle');
  await page.keyboard.press('Space');
  await page.waitForSelector('#advanced-view:not([hidden])');
  assert.equal(new URL(page.url()).hash, '#session?view=advanced');
  await page.locator('#replay-button').click();
  assert.match(await page.locator('#check-status').map(element => element.textContent).wait(), /matches the fixture/);
  await page.locator('#verify-button').click();
  assert.match(await page.locator('#check-status').map(element => element.textContent).wait(), /found 1 issue/);
  await page.locator('#disagree-button').click();
  assert.match(await page.locator('#audit-status').map(element => element.textContent).wait(), /saved locally/);
  assert.match(await page.locator('#audit-list').map(element => element.textContent).wait(), /not sent/);
  await page.screenshot({ path: path.join(root, '.hallmark', 'shots', 'browser-advanced.png'), fullPage: true });

  await page.locator('[data-route-link="label"]').click();
  await page.waitForSelector('#label-screen:not([hidden])');
  const consentedPath = path.join(temporary, 'consented.json');
  await fsp.writeFile(consentedPath, JSON.stringify({ ...sample, provenance: 'consented_d1' }));
  const labelSessionInput = await page.$('#label-session-file');
  await labelSessionInput.uploadFile(consentedPath);
  await page.locator('#annotator-name').fill('recording-check');
  await page.locator('#label-setup button[type="submit"]').click();
  await page.waitForSelector('#label-error:not([hidden])');
  assert.match(await page.locator('#label-error-text').map(element => element.textContent).wait(), /recording is required/);
  await page.evaluate(() => { document.getElementById('label-session-file').value = ''; });

  const first = await completeAnnotationPass(page, 'browser-a', downloads);
  await page.locator('#second-pass').click();
  const second = await completeAnnotationPass(page, 'browser-b', downloads);
  assert.notEqual(first.annotations[0].annotator, second.annotations[0].annotator);
  assert.deepEqual(first.annotations[0].windows, second.annotations[0].windows);
  assert.equal(second.annotations.some(annotation => annotation.annotator === 'browser-a'), false);
  await page.screenshot({ path: path.join(root, '.hallmark', 'shots', 'browser-label.png'), fullPage: true });

  await page.evaluate(() => { location.hash = 'session'; });
  await page.waitForSelector('#session-screen:not([hidden])');
  for (const width of [320, 390, 768, 1280, 1920]) {
    await page.setViewport({ width, height: 800 });
    const dimensions = await page.evaluate(() => ({
      viewport: innerWidth,
      document: document.documentElement.scrollWidth,
      body: document.body.scrollWidth,
    }));
    assert.ok(dimensions.document <= dimensions.viewport, `document overflows at ${width}: ${JSON.stringify(dimensions)}`);
    assert.ok(dimensions.body <= dimensions.viewport, `body overflows at ${width}: ${JSON.stringify(dimensions)}`);
    if (width === 390) assert.equal(await page.$eval('.timeline-hint', element => getComputedStyle(element).display), 'block');
    if (width === 1280) assert.equal(await page.$eval('.timeline-hint', element => getComputedStyle(element).display), 'none');
  }

  const emptyPath = path.join(temporary, 'empty.json');
  await fsp.writeFile(emptyPath, JSON.stringify({ ...sample, receipts: [] }));
  const sessionInput = await page.$('#session-import');
  await sessionInput.uploadFile(emptyPath);
  await page.waitForSelector('#session-empty:not([hidden])');
  const invalidPath = path.join(temporary, 'invalid.json');
  await fsp.writeFile(invalidPath, '{not json');
  await sessionInput.uploadFile(invalidPath);
  await page.waitForSelector('#session-error:not([hidden])');
  assert.match(await page.locator('#session-error-text').map(element => element.textContent).wait(), /not valid JSON/);
  await page.locator('#session-retry').click();
  await page.waitForSelector('#session-content:not([hidden])');
  assert.deepEqual(errors, []);
  assert.deepEqual(external, []);
});
