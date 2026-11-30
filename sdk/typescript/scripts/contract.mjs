// SPDX-License-Identifier: AGPL-3.0-only
// Runs the SDK's contract test against a real tandem-server. One command does everything:
//   1. create a uniquely named database on the PostgreSQL server in TANDEM_TEST_DATABASE_URL
//   2. migrate it and print a one-time sign-in code for a throwaway member
//   3. start `tandem-server serve` on a free loopback port
//   4. run test/contract/contract.test.js against it
//   5. stop the server and drop the database, even when the tests fail
// Needs TANDEM_TEST_DATABASE_URL, an admin URL that may CREATE and DROP DATABASE. It is never printed.
// Optional: TANDEM_SERVER_BIN (default ../../target/debug/tandem-server), TANDEM_SKIP_BUILD=1 to skip cargo build.
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { createWriteStream } from 'node:fs';
import { mkdtemp } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import pg from 'pg';

const here = path.dirname(fileURLToPath(import.meta.url));
const pkgRoot = path.resolve(here, '..');
const repoRoot = path.resolve(pkgRoot, '../..');
const serverBin = process.env.TANDEM_SERVER_BIN ?? path.join(repoRoot, 'target/debug/tandem-server');

function fail(message) {
  console.error(`contract: ${message}`);
  process.exit(2);
}

const adminUrl = process.env.TANDEM_TEST_DATABASE_URL;
if (!adminUrl) fail('set TANDEM_TEST_DATABASE_URL to an admin URL for the test PostgreSQL server (not printed).');

function freePort() {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.unref();
    probe.on('error', reject);
    probe.listen(0, '127.0.0.1', () => {
      const { port } = probe.address();
      probe.close(() => resolve(port));
    });
  });
}

function run(args, env, logPath) {
  return new Promise((resolve, reject) => {
    const child = spawn(serverBin, args, { env, stdio: ['ignore', 'pipe', 'pipe'] });
    const log = createWriteStream(logPath, { flags: 'a' });
    let stdout = '';
    // stdout carries the one-time sign-in code, so it is kept in memory and never written to the log.
    child.stdout.on('data', (chunk) => {
      stdout += chunk;
    });
    child.stderr.on('data', (chunk) => log.write(chunk));
    child.on('error', reject);
    child.on('close', (code) => {
      log.end();
      resolve({ code, stdout });
    });
  });
}

async function waitForServer(origin, server) {
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline) {
    if (server.exitCode !== null) throw new Error(`server exited with ${server.exitCode}`);
    try {
      const response = await fetch(`${origin}/api/v1/me`, { signal: AbortSignal.timeout(2000) });
      if (response.status === 401) return;
    } catch {
      // not listening yet
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error('server did not start within 60 s');
}

async function main() {
  if (process.env.TANDEM_SKIP_BUILD !== '1') {
    const build = spawnSync('cargo', ['build', '-p', 'tandem-server'], { cwd: repoRoot, stdio: 'inherit' });
    if (build.status !== 0) fail('cargo build -p tandem-server failed; the server is not built.');
  }

  const workDir = await mkdtemp(path.join(os.tmpdir(), 'tandem-sdk-contract-'));
  const serverLog = path.join(workDir, 'server.log');

  const admin = new pg.Client({ connectionString: adminUrl });
  await admin.connect();
  const dbName = `tandem_sdk_contract_${randomBytes(6).toString('hex')}`;
  await admin.query(`CREATE DATABASE "${dbName}"`);

  const dbUrl = new URL(adminUrl);
  dbUrl.pathname = `/${dbName}`;
  const env = { ...process.env, DATABASE_URL: dbUrl.href };

  let server;
  let exitCode = 1;
  try {
    const migrate = await run(['migrate'], env, serverLog);
    if (migrate.code !== 0) throw new Error(`migrate failed (log: ${serverLog})`);

    const handle = `sdk-${randomBytes(4).toString('hex')}`;
    const invite = await run(['invite', handle], env, serverLog);
    const signInCode = invite.stdout.trim().split('\n').pop();
    if (invite.code !== 0 || !signInCode) throw new Error(`invite failed (log: ${serverLog})`);

    const port = await freePort();
    const origin = `http://127.0.0.1:${port}`;
    server = spawn(serverBin, ['serve', '--origin', origin, '--listen', `127.0.0.1:${port}`], {
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const serverOut = createWriteStream(serverLog, { flags: 'a' });
    server.stdout.pipe(serverOut);
    server.stderr.pipe(serverOut);
    await waitForServer(origin, server);

    const tests = spawnSync(process.execPath, ['--test', path.join(pkgRoot, 'dist/test/contract/contract.test.js')], {
      cwd: pkgRoot,
      stdio: 'inherit',
      env: {
        ...process.env,
        TANDEM_CONTRACT_ORIGIN: origin,
        TANDEM_CONTRACT_HANDLE: handle,
        TANDEM_CONTRACT_CODE: signInCode,
        // The test only nudges the worker queue (as api.rs drain() does); it never reads tokens or codes from here.
        TANDEM_CONTRACT_DATABASE_URL: dbUrl.href,
      },
    });
    exitCode = tests.status ?? 1;
    if (exitCode !== 0) console.error(`contract: tests failed; server log: ${serverLog}`);
  } catch (error) {
    console.error(`contract: ${error.message}`);
    exitCode = 1;
  } finally {
    if (server && server.exitCode === null) {
      server.kill('SIGTERM');
      await new Promise((resolve) => server.once('close', resolve));
    }
    await admin.query(`DROP DATABASE IF EXISTS "${dbName}" WITH (FORCE)`);
    await admin.end();
    console.error(`contract: server stopped, database ${dbName} dropped.`);
  }
  process.exit(exitCode);
}

main().catch((error) => fail(error.message));
