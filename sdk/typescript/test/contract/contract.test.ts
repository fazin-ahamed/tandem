// SPDX-License-Identifier: AGPL-3.0-only
// Runs against a real tandem-server started by scripts/contract.mjs (use `pnpm test:contract`).
// It drives the consent flow the way crates/server/tests/api.rs does, then checks the SDK against live responses.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { before, describe, it } from 'node:test';
import pg from 'pg';
import { reserveFull, schema } from '../../examples/reserve-full.js';
import { Tandem, TandemError, type Measurement, type Project, type TokenSet } from '../../src/index.js';

const ORIGIN = required('TANDEM_CONTRACT_ORIGIN');
const DATABASE_URL = required('TANDEM_CONTRACT_DATABASE_URL');
const HANDLE = required('TANDEM_CONTRACT_HANDLE');
const SIGN_IN_CODE = required('TANDEM_CONTRACT_CODE');
const REDIRECT = 'http://127.0.0.1:53682/callback';
const ACCEPTED_POLICIES = new Set(['strict-v5']);
const ALL_SCOPES = ['profile:read', 'projects:read', 'time:read', 'measurements:create', 'analytics:read', 'evidence:read', 'identity:read'] as const;
const HOUR = 3_600_000;

function required(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set; run this through scripts/contract.mjs`);
  return value;
}

/** Session cookie + Origin, as a browser would send on changes. Only the dashboard flow uses these routes. */
interface Session {
  cookie: string;
}

async function session(): Promise<Session> {
  const reply = await fetch(`${ORIGIN}/api/v1/auth/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', origin: ORIGIN },
    body: JSON.stringify({ code: SIGN_IN_CODE }),
  });
  assert.equal(reply.status, 204, 'sign-in with the one-time code');
  const cookie = reply.headers.get('set-cookie')?.split(';')[0] ?? '';
  assert.ok(cookie.startsWith('tandem_session='), 'a session cookie was set');
  return { cookie };
}

async function dashboard(path: string, init: { method?: string; body?: unknown; session: Session }): Promise<Response> {
  return fetch(`${ORIGIN}${path}`, {
    method: init.method ?? 'GET',
    headers: {
      cookie: init.session.cookie,
      origin: ORIGIN,
      ...(init.body === undefined ? {} : { 'content-type': 'application/json' }),
    },
    body: init.body === undefined ? undefined : JSON.stringify(init.body),
  });
}

async function deviceFor(s: Session, label: string): Promise<{ token: string; deviceId: string }> {
  const code = await dashboard('/api/v1/devices/pairing-codes', { method: 'POST', body: { label }, session: s });
  assert.equal(code.status, 201);
  const { code: pairing } = (await code.json()) as { code: string };
  const registered = await fetch(`${ORIGIN}/api/v1/devices/register`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ code: pairing, platform: 'linux' }),
  });
  assert.equal(registered.status, 201);
  const body = (await registered.json()) as { token: string; device_id: string };
  return { token: body.token, deviceId: body.device_id };
}

async function createProject(token: string, name: string): Promise<string> {
  const reply = await fetch(`${ORIGIN}/api/v1/projects`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
    body: JSON.stringify({ name }),
  });
  assert.equal(reply.status, 201);
  return ((await reply.json()) as { id: string }).id;
}

/**
 * Ten minutes of editing in bounded samples, followed by an editor heartbeat. The two projects use
 * separate times: activity on two projects at once is a conflict, and strict-v5 credits neither.
 */
function activity(
  deviceId: string,
  firstSequence: number,
  projectId: string,
  startMinutesAgo: number,
  heartbeatMinutesAgo: number,
): Record<string, unknown>[] {
  const base = {
    schema_version: 1,
    device_id: deviceId,
    boot_id: '00000000-0000-0000-0000-000000000007',
    source_id: 'vscode',
    source_version: '1.0.0',
    project_id: projectId,
    project_basis: 'workspace',
  };
  const start = Date.now() - startMinutesAgo * 60_000;
  return [
    { ...base, event_id: randomUUID(), sequence: firstSequence, event_type: 'focus.sample',
      actor: 'human', actor_basis: 'observed_interaction', occurred_at_ms: start-1,
      payload: {surface:'editor', focused:true} },
    ...Array.from({ length: 30 }, (_, i) => ({
      ...base,
      event_id: randomUUID(),
      sequence: firstSequence + i + 1,
      event_type: 'human.activity.span',
      actor: 'human',
      actor_basis: 'observed_interaction',
      occurred_at_ms: start + i * 20_000,
      duration_ms: 20_000,
      payload: { surface: 'editor', activity: 'edit' },
    })),
    {
      ...base,
      event_id: randomUUID(),
      sequence: firstSequence + 31,
      event_type: 'editor.heartbeat',
      actor: 'unknown',
      actor_basis: 'observed_interaction',
      occurred_at_ms: Date.now() - heartbeatMinutesAgo * 60_000,
      payload: { write: true },
    },
  ];
}

async function authorize(
  client: Tandem,
  s: Session,
  clientId: string,
  projectIds: string[],
): Promise<TokenSet & { clientId: string }> {
  const started = await client.oauth.authorizeUrl({ clientId, redirectUri: REDIRECT, scopes: ALL_SCOPES });
  const url = new URL(started.url);
  assert.equal(url.origin, ORIGIN);
  assert.equal(url.pathname, '/oauth/authorize');
  assert.equal(url.searchParams.get('code_challenge_method'), 'S256');

  const consent = await dashboard(`/api/v1/oauth/authorize?${url.searchParams.toString()}`, { session: s });
  assert.equal(consent.status, 200);
  const shown = (await consent.json()) as { redirect_host: string; scopes: unknown[] };
  assert.equal(shown.redirect_host, '127.0.0.1');
  assert.equal(shown.scopes.length, ALL_SCOPES.length);

  const decided = await dashboard('/api/v1/oauth/authorize', {
    method: 'POST',
    session: s,
    body: {
      client_id: clientId,
      redirect_uri: REDIRECT,
      scope: url.searchParams.get('scope'),
      state: started.state,
      code_challenge: started.codeChallenge,
      code_challenge_method: 'S256',
      approve: true,
      project_ids: projectIds,
    },
  });
  assert.equal(decided.status, 200);
  const { redirect } = (await decided.json()) as { redirect: string };

  const { code } = client.oauth.parseCallback(redirect, { state: started.state });
  const tokens = await client.oauth.exchange({ clientId, code, redirectUri: REDIRECT, codeVerifier: started.codeVerifier });
  return { ...tokens, clientId };
}

/** The suite is one client address making more calls than its budget on a fast machine, so wait as the server asks. */
const direct = globalThis.fetch;
globalThis.fetch = async (input, init) => {
  for (let tries = 0; ; tries++) {
    const reply = await direct(input, init);
    if (reply.status !== 429 || tries === 5) return reply;
    await reply.body?.cancel();
    await new Promise((done) => setTimeout(done, Number(reply.headers.get('retry-after') ?? 1) * 1000));
  }
};

describe('contract: SDK against tandem-server', () => {
  let s: Session;
  let clientId: string;
  let granted: string;
  let notGranted: string;
  let tokens: TokenSet;
  let app: Tandem;
  const window = () => ({ from: new Date(Date.now() - 24 * HOUR), to: new Date(Date.now() + 24 * HOUR) });

  before(async () => {
    s = await session();
    const created = await dashboard('/api/v1/apps', {
      method: 'POST',
      session: s,
      body: { name: 'SDK contract', redirect_uris: [REDIRECT] },
    });
    assert.equal(created.status, 201);
    clientId = ((await created.json()) as { client_id: string }).client_id;

    const member = await deviceFor(s, 'contract laptop');
    granted = await createProject(member.token, 'Granted orchard');
    notGranted = await createProject(member.token, 'Private garden');
    const batch = await fetch(`${ORIGIN}/api/v1/events/batch`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${member.token}` },
      body: JSON.stringify({
        events: [
          ...activity(member.deviceId, 1, granted, 60, 40),
          ...activity(member.deviceId, 33, notGranted, 20, 10),
        ],
      }),
    });
    assert.equal(batch.status, 202);
    // Same as crates/server/tests/api.rs drain(): make the ledger worker reconcile this member now, not after its delay.
    const queue = new pg.Client({ connectionString: DATABASE_URL });
    await queue.connect();
    await queue.query('UPDATE dirty_users SET due_at = now()');
    await queue.end();
    const outcomes = ((await batch.json()) as { results?: Array<{ status: string }> }).results?.map((r) => r.status);
    assert.deepEqual(outcomes, Array(64).fill('accepted'), 'every event was accepted');

    const client = new Tandem({ baseUrl: ORIGIN });
    tokens = await authorize(client, s, clientId, [granted]);
    app = new Tandem({ baseUrl: ORIGIN, accessToken: tokens.accessToken });
  });

  it('oauth: the exchange returns a bearer token, a rotated refresh token and the granted scopes', () => {
    assert.equal(tokens.tokenType, 'Bearer');
    assert.equal(tokens.expiresIn, 1800);
    assert.ok(tokens.refreshToken.length > 20);
    for (const scope of ALL_SCOPES) assert.ok(tokens.scope.includes(scope), `scope ${scope} granted`);
  });

  it('me: returns the minimal identity for the token subject', async () => {
    const me = await app.me.get();
    assert.equal(me.handle, HANDLE);
  });

  it('me: an app given identity:read learns Hack Club\'s ID of the linked account, and only then', async () => {
    const before = await app.me.get();
    assert.equal(before.hackclub ?? null, null, 'no link, nothing to say');
    const db = new pg.Client({ connectionString: DATABASE_URL });
    await db.connect();
    await db.query(
      "INSERT INTO identities (issuer, subject, user_id, verification_status, ysws_eligible) SELECT 'https://auth.hackclub.test', 'ident!contract', id, 'verified', true FROM users WHERE handle = $1",
      [HANDLE],
    );
    await db.end();
    const me = await app.me.get();
    assert.equal(me.hackclub?.subject, 'ident!contract');
    assert.equal(me.hackclub?.ysws_eligible, true);
  });

  it('projects: lists only the project the member shared, and refuses the other by id', async () => {
    const projects: Project[] = await app.projects.list();
    assert.deepEqual(projects.map((p) => p.id), [granted]);
    assert.equal((await app.projects.get(granted)).id, granted);
    await assert.rejects(app.projects.get(notGranted), (e: unknown) => e instanceof TandemError && e.code === 'not_found' && e.status === 404);
  });

  it('time: a project total is a number once the worker has counted the activity, and the policy is accepted', async () => {
    // An early read can show an empty ledger (0) before the worker has counted the batch, so wait for positive time.
    const deadline = Date.now() + 60_000;
    let result = await app.projects.time(granted, window());
    while ((result.total_seconds ?? 0) <= 0 && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      result = await app.projects.time(granted, window());
    }
    assert.notEqual(result.total_seconds, null, 'the ledger published a total');
    assert.equal(result.total_seconds, 600, 'ten minutes of bounded samples count once');
    assert.ok(ACCEPTED_POLICIES.has(result.policy_id), `policy ${result.policy_id} is accepted`);
    assert.equal(result.project_id, granted);
    assert.match(result.estimator_version ?? '', /^\d+\.\d+\.\d+$/);
    assert.match(result.input_digest ?? '', /^sha256:[a-f0-9]{64}$/);
    assert.ok(Number.isSafeInteger(result.input_cutoff_ms));
  });

  it('time: the global total excludes the project the member did not share', async () => {
    const projectTotal = await app.projects.time(granted, window());
    const global = await app.time.get(window());
    assert.equal(global.total_seconds, projectTotal.total_seconds, 'only the shared project counts');
  });

  it('days and analytics: return the documented shapes', async () => {
    const days = await app.days.get(window());
    assert.ok(days.days.some((d) => d.project_id === granted));
    const perProject = await app.projects.days(granted, window());
    assert.equal(perProject.revision, days.revision);
    const analytics = await app.projects.analytics(granted, window());
    assert.ok(Array.isArray(analytics.harnesses));
  });

  let measurement: Measurement;
  const key = `contract-${randomUUID()}`;

  it('measurements: pinning twice with one key returns the same record', async () => {
    const pinned = window();
    const first = await app.measurements.create({ projectId: granted, ...pinned, idempotencyKey: key });
    measurement = first;
    const replay = await app.measurements.create({ projectId: granted, ...pinned, idempotencyKey: key });
    assert.equal(replay.id, first.id);
    assert.equal(first.superseded, false);
    assert.equal(first.project_id, granted);
    const fetched = await app.measurements.get(first.id);
    assert.equal(fetched.id, first.id);
    assert.equal(fetched.total_seconds, first.total_seconds);
    assert.equal(fetched.estimator_version, first.estimator_version);
    assert.equal(fetched.input_digest, first.input_digest);
    assert.equal(fetched.input_cutoff_ms, first.input_cutoff_ms);
  });

  it('measurements: the owner can page history but an OAuth app cannot list it', async () => {
    const reply = await dashboard('/api/v1/measurements?limit=1', { session: s });
    assert.equal(reply.status, 200);
    const history = await reply.json() as { measurements: Measurement[]; next: string | null };
    assert.equal(history.measurements[0]?.id, measurement.id);
    assert.equal(history.measurements[0]?.input_digest, measurement.input_digest);
    assert.equal(history.next, null);
    const denied = await fetch(`${ORIGIN}/api/v1/measurements`, {
      headers: { authorization: `Bearer ${tokens.accessToken}` },
    });
    assert.equal(denied.status, 403);
  });

  it('compares only the same exact stored window, even when the two display strings match', async () => {
    const w = window();
    const floor = Math.floor(w.from.getTime() / 1000) * 1000;
    const a = await app.measurements.create({projectId: granted, from: new Date(floor + 100), to: w.to});
    const b = await app.measurements.create({projectId: granted, from: new Date(floor + 900), to: w.to});
    const c = await app.measurements.create({projectId: granted, from: new Date(floor + 100), to: w.to});
    assert.equal(a.from_ms, floor + 100);
    assert.equal(b.from_ms, floor + 900);
    assert.equal(c.to_ms, w.to.getTime());
    const pin = (m: Measurement) => ({measurementId: m.id, projectId: granted, revision: m.revision});
    assert.deepEqual(await app.measurements.compare(pin(a), pin(b)),
      {state: 'scope_mismatch', changeMilliseconds: null, displayedChangeSeconds: null});
    assert.deepEqual(await app.measurements.compare(pin(a), pin(c)),
      {state: 'comparable', coverage: a.status, changeMilliseconds: 0, displayedChangeSeconds: 0});
    const other = await authorize(new Tandem({baseUrl: ORIGIN}), s, clientId, [granted]);
    const otherReader = new Tandem({baseUrl: ORIGIN, accessToken: other.accessToken});
    const own = await otherReader.measurements.create({projectId: granted, from: new Date(floor + 100), to: w.to});
    await assert.rejects(otherReader.measurements.compare(pin(own), pin(a)),
      (e: unknown) => e instanceof TandemError && e.status === 404);
  });

  it('joint checks one grant and a separately authorized full hold survives retries and rollback', async () => {
    const now=Date.now();
    const split=async (a:number,b:number) => app.measurements.create({projectId:granted,
      from:new Date(now-a*60_000),to:new Date(now-b*60_000)});
    const parts=await Promise.all([split(59,57),split(57,55),split(59,53),split(59,57)]);
    const pins=parts.map(m=>({measurementId:m.id,projectId:granted,revision:m.revision,allocatedMs:m.total_milliseconds}));
    const [a,b,c,d]=pins;
    assert.ok(a && b && c && d);
    assert.equal(a.allocatedMs,120_000);
    assert.equal(await app.measurements.joint([a,b],c,120_000),'established');
    assert.equal(await app.measurements.joint([a,b],c,120_001),'not_enough_new');
    const scopeId=randomUUID(), memberId=(await app.me.get()).id;
    const pool=new pg.Pool({connectionString:DATABASE_URL,max:8});
    try {
      await pool.query(schema);
      await pool.query('INSERT INTO claim_scope(scope_id,program_id,member_id,project_id) VALUES($1,$2,$3,$4)',
        [scopeId,randomUUID(),memberId,granted]);
      const approved=async (pin:typeof a) => {
        const approvalId=randomUUID();
        await pool.query("INSERT INTO claim_approval VALUES($1,$2,$3,$4,$5,now()+interval '1 hour',false)",
          [scopeId,approvalId,pin!.measurementId,pin!.revision,pin!.allocatedMs]);
        return {scopeId,approvalId,requestId:randomUUID()};
      };
      const contender=await approved(a), rival=await approved(d), adjacent=await approved(b);
      // Two distinct, independently approved pins claim exactly the same time.
      const race=await Promise.all([reserveFull(pool,app,contender),reserveFull(pool,app,rival)]);
      assert.deepEqual([...race].sort(),['reserved','unresolved']);
      const first=race[0]==='reserved'?contender:rival;
      const sameRange=race[0]==='reserved'?rival:contender;
      // One payload and key, in eight simultaneous workers. Retry after response loss.
      for(let i=0;i<4;i++){
        const calls=Array.from({length:8},()=>reserveFull(pool,app,first));
        assert.deepEqual(await Promise.all(calls),Array(8).fill('reserved'));
      }
      assert.equal(await reserveFull(pool,app,{...sameRange,requestId:first.requestId}),'conflict');
      assert.equal(await reserveFull(pool,app,sameRange),'unresolved');
      // A failure after the generation change must roll back both writes.
      await pool.query('ALTER TABLE claim_reservation ADD CONSTRAINT reject_fixture CHECK(false) NOT VALID');
      await assert.rejects(reserveFull(pool,app,adjacent),(e:unknown)=>(e as {code:string}).code==='23514');
      assert.equal((await pool.query('SELECT generation FROM claim_scope')).rows[0].generation,'1');
      await pool.query('ALTER TABLE claim_reservation DROP CONSTRAINT reject_fixture');
      assert.equal(await reserveFull(pool,app,adjacent),'reserved');
      assert.equal((await pool.query('SELECT * FROM claim_reservation')).rowCount,2);
      await pool.query('UPDATE claim_approval SET revoked=true');
      assert.equal(await reserveFull(pool,app,first),'unresolved');
    } finally {await pool.end();}
  });

  it('measurements: a stale expected_revision is refused with revision_changed', async () => {
    await assert.rejects(
      app.measurements.create({ projectId: granted, ...window(), expectedRevision: 'rev_999999999' }),
      (e: unknown) => e instanceof TandemError && e.code === 'revision_changed' && e.status === 409,
    );
  });

  it('evidence: summaries exist for the measurement and for the project window', async () => {
    const forMeasurement = await app.evidence.summary({ measurementId: measurement.id });
    assert.ok(Array.isArray(forMeasurement.credit));
    assert.ok(Array.isArray(forMeasurement.reasons));
    const w = window();
    const forProject = await app.evidence.summary({ projectId: granted, from: w.from, to: w.to });
    assert.equal(typeof forProject.status, 'string');
  });

  it('refresh: rotates tokens, and reusing an old refresh token ends the grant', async () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    const rotated = await client.oauth.refresh({ clientId, refreshToken: tokens.refreshToken });
    assert.notEqual(rotated.refreshToken, tokens.refreshToken);
    const fresh = new Tandem({ baseUrl: ORIGIN, accessToken: rotated.accessToken });
    assert.equal((await fresh.me.get()).handle, HANDLE);

    await assert.rejects(
      client.oauth.refresh({ clientId, refreshToken: tokens.refreshToken }),
      (e: unknown) => e instanceof TandemError && e.code === 'invalid_grant',
    );
    await assert.rejects(fresh.me.get(), (e: unknown) => e instanceof TandemError && e.code === 'unauthorized' && e.status === 401);
  });

  it('revoke: ends the grant at once', async () => {
    const client = new Tandem({ baseUrl: ORIGIN });
    const second = await authorize(client, s, clientId, [granted]);
    const live = new Tandem({ baseUrl: ORIGIN, accessToken: second.accessToken });
    assert.equal((await live.me.get()).handle, HANDLE);
    await client.oauth.revoke({ clientId, token: second.accessToken });
    await assert.rejects(live.me.get(), (e: unknown) => e instanceof TandemError && e.code === 'unauthorized');
  });

  it('errors: a bogus token gets unauthorized with the status and no leaked token', async () => {
    const bogus = 'tnd_access_NOT_A_REAL_TOKEN_0000000000';
    const client = new Tandem({ baseUrl: ORIGIN, accessToken: bogus });
    await assert.rejects(client.me.get(), (e: unknown) => {
      assert.ok(e instanceof TandemError);
      assert.equal(e.code, 'unauthorized');
      assert.equal(e.status, 401);
      assert.ok(!e.message.includes(bogus));
      return true;
    });
  });
});
