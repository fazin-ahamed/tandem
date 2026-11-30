// SPDX-License-Identifier: AGPL-3.0-only
// A server-side Tandem app: connect, callback, fetch hours, verify webhooks. Node 22, node:http and the SDK only.
// Run `pnpm build` first. Keep the client secret on the server, never in a page or a native app.
import { createServer } from 'node:http';
import { randomBytes } from 'node:crypto';
import { Tandem, TandemError, webhooks } from '@tandem/sdk';

const env = (name) => {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is required`);
  return value;
};

const config = {
  baseUrl: env('TANDEM_BASE_URL'), // https://tandem.example, or http://localhost:8080 for development
  clientId: env('TANDEM_CLIENT_ID'),
  clientSecret: env('TANDEM_CLIENT_SECRET'),
  redirectUri: env('TANDEM_REDIRECT_URI'), // must match the redirect URI registered for the app exactly
  webhookSecret: env('TANDEM_WEBHOOK_SECRET'),
  port: Number(process.env.TANDEM_PORT ?? 3000),
};

// Policies your program accepts. Check every total against this list before you count it.
const ACCEPTED_POLICIES = new Set(['strict-v1']);
const SCOPES = ['projects:read', 'time:read'];

// In-memory stores for the example only. Use a database with encryption at rest in production.
const pending = new Map(); // state -> { sessionId, codeVerifier }
const sessions = new Map(); // sessionId -> TokenSet
const seenDeliveries = new Set(); // webhook ids already handled; receivers must dedupe

const tandem = new Tandem({ baseUrl: config.baseUrl });

function sessionIdFrom(req) {
  return /(?:^|;\s*)sid=([A-Za-z0-9_-]+)/.exec(req.headers.cookie ?? '')?.[1];
}

function send(res, status, body, headers = {}) {
  res.writeHead(status, { 'content-type': 'application/json', ...headers });
  res.end(JSON.stringify(body));
}

async function readRaw(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  return new Uint8Array(Buffer.concat(chunks));
}

/** Refreshes near expiry. The new refresh token replaces the old one at once, because the old one is now dead. */
async function currentTokens(sid) {
  const tokens = sid ? sessions.get(sid) : undefined;
  if (!tokens) return undefined;
  if (tokens.expiresAt.getTime() - Date.now() > 60_000) return tokens;
  const rotated = await tandem.oauth.refresh({ clientId: config.clientId, clientSecret: config.clientSecret, refreshToken: tokens.refreshToken });
  sessions.set(sid, rotated);
  return rotated;
}

async function hours(res, sid) {
  const tokens = await currentTokens(sid);
  if (!tokens) return send(res, 401, { error: 'connect first at /login' });
  const client = new Tandem({ baseUrl: config.baseUrl, accessToken: tokens.accessToken });
  const window = { from: new Date(Date.now() - 30 * 86_400_000), to: new Date() };
  const projects = await client.projects.list();
  const rows = [];
  for (const project of projects) {
    const time = await client.projects.time(project.id, window);
    if (!ACCEPTED_POLICIES.has(time.policy_id)) {
      rows.push({ name: project.name, status: 'unsupported_policy', policy_id: time.policy_id });
    } else if (time.total_seconds === null) {
      // null means no usable records. It is not zero, so do not show it as zero.
      rows.push({ name: project.name, status: 'no_usable_records' });
    } else {
      rows.push({ name: project.name, hours: time.total_seconds / 3600, revision: time.revision, status: time.status });
    }
  }
  send(res, 200, { rows });
}

async function callback(req, res, url) {
  const sid = sessionIdFrom(req);
  const state = url.searchParams.get('state') ?? '';
  const entry = pending.get(state);
  if (!sid || !entry || entry.sessionId !== sid) return send(res, 400, { error: 'unknown or expired sign-in' });
  pending.delete(state);
  const { code } = tandem.oauth.parseCallback(url, { state });
  const tokens = await tandem.oauth.exchange({
    clientId: config.clientId,
    clientSecret: config.clientSecret,
    code,
    redirectUri: config.redirectUri,
    codeVerifier: entry.codeVerifier,
  });
  sessions.set(sid, tokens);
  send(res, 200, { connected: true, scope: tokens.scope });
}

async function login(res) {
  // Always a new ID. Reusing one the browser already holds would let whoever planted it read these hours.
  const sid = randomBytes(24).toString('base64url');
  const started = await tandem.oauth.authorizeUrl({ clientId: config.clientId, redirectUri: config.redirectUri, scopes: SCOPES });
  pending.set(started.state, { sessionId: sid, codeVerifier: started.codeVerifier });
  res.writeHead(302, { location: started.url, 'set-cookie': `sid=${sid}; HttpOnly; Secure; SameSite=Lax; Path=/` });
  res.end();
}

async function webhook(req, res) {
  const raw = await readRaw(req);
  let event;
  try {
    event = await webhooks.verify({ headers: req.headers, body: raw, secret: config.webhookSecret });
  } catch (error) {
    // A bad signature is the sender's problem to hear about, not a server failure.
    return send(res, 400, { error: error instanceof TandemError ? error.code : 'invalid' });
  }
  if (seenDeliveries.has(event.id)) return send(res, 200, { duplicate: true });
  seenDeliveries.add(event.id);
  // Handle the event: for project.time.updated, re-read the affected project's time.
  console.log('webhook', event.type);
  send(res, 200, { ok: true });
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? '/', 'http://localhost');
  try {
    if (req.method === 'GET' && url.pathname === '/login') return await login(res);
    if (req.method === 'GET' && url.pathname === '/callback') return await callback(req, res, url);
    if (req.method === 'GET' && url.pathname === '/hours') return await hours(res, sessionIdFrom(req));
    if (req.method === 'POST' && url.pathname === '/webhooks') return await webhook(req, res);
    send(res, 404, { error: 'not found' });
  } catch (error) {
    if (error instanceof TandemError) {
      // Log the stable code only. Never log tokens, codes or request bodies.
      console.error('tandem error', error.code, error.status ?? '');
      return send(res, 502, { error: error.code });
    }
    console.error('unexpected error');
    send(res, 500, { error: 'internal' });
  }
});

server.listen(config.port, '127.0.0.1', () => console.log(`listening on 127.0.0.1:${config.port}`));
