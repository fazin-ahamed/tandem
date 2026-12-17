// SPDX-License-Identifier: AGPL-3.0-only
// What a program organizer runs on the server when someone submits a project: confirm who they are, pin the hours
// as a record that will not change, refuse a second claim on the same time, and keep what a reviewer needs.
// Node 22 and the SDK only. Run `pnpm build` first. The access token comes from the OAuth flow in server.mjs, with the
// scopes `profile:read identity:read projects:read time:read measurements:create evidence:read`.
//
//   TANDEM_BASE_URL=http://localhost:8080 TANDEM_ACCESS_TOKEN=... \
//     node examples/organizer.mjs PROJECT_ID 2026-11-01T00:00:00Z 2026-12-01T00:00:00Z SUBMISSION_ID
import { Tandem, TandemError } from '@tandem/sdk';

const [projectId, from, to, submissionId] = process.argv.slice(2);
if (!projectId || !from || !to || !submissionId) {
  console.error('usage: organizer.mjs PROJECT_ID FROM TO SUBMISSION_ID');
  process.exit(2);
}
const baseUrl = process.env.TANDEM_BASE_URL;
const accessToken = process.env.TANDEM_ACCESS_TOKEN;
if (!baseUrl || !accessToken) throw new Error('TANDEM_BASE_URL and TANDEM_ACCESS_TOKEN are required');

// Policies your program accepts. A figure under any other policy is refused, never converted.
const ACCEPTED_POLICIES = new Set(['strict-v1']);
// Your own claims, keyed by Tandem member. Use a database with a unique constraint in production: two programs, or two
// submissions, must not be paid for the same minutes.
const claims = new Map(); // memberId -> [{ from, to, submissionId }]

const tandem = new Tandem({ baseUrl, accessToken });

try {
  const me = await tandem.me.get();
  // Hack Club's own ID of the account, present only when the member allowed `identity:read`. Match it to the person
  // you signed in with Hack Club. A handle is not an identity: members can change theirs.
  const hackClubId = me.hackclub?.subject ?? null;
  if (!hackClubId) throw new Error('This member has not linked Hack Club, or has not allowed identity:read.');
  if (me.hackclub.ysws_eligible === false) throw new Error('Hack Club says this account is not eligible.');

  const mine = claims.get(me.id) ?? [];
  const clash = mine.find((c) => new Date(from) < new Date(c.to) && new Date(to) > new Date(c.from));
  if (clash) throw new Error(`Those hours were already claimed by submission ${clash.submissionId}.`);

  // The figure is read first and pinned with its revision, so a record cannot be made from a number the member has not seen.
  const live = await tandem.projects.time(projectId, { from, to });
  if (!ACCEPTED_POLICIES.has(live.policy_id)) throw new Error(`Unsupported policy ${live.policy_id}.`);
  if (live.total_seconds === null) throw new Error('No usable records for that range. That is not zero hours.');

  // A stable key per submission: a retry after a crash returns the same record, never a second one.
  const pinned = await tandem.measurements.create({
    projectId,
    from,
    to,
    expectedRevision: live.revision,
    idempotencyKey: `submission-${submissionId}`,
  });
  const evidence = await tandem.evidence.summary({ measurementId: pinned.id });
  mine.push({ from, to, submissionId });
  claims.set(me.id, mine);

  // Keep this with the submission. Reviewers read it, and the pinned record keeps the same figure for 90 days.
  console.log(
    JSON.stringify(
      {
        submission: submissionId,
        tandem_member: me.id,
        hack_club_id: hackClubId,
        measurement: { id: pinned.id, total_seconds: pinned.total_seconds, policy_id: pinned.policy_id, revision: pinned.revision, expires_at: pinned.expires_at },
        evidence,
      },
      null,
      2,
    ),
  );
} catch (error) {
  if (error instanceof TandemError) console.error(`Tandem said ${error.status ?? ''} ${error.code}: ${error.message}`);
  else console.error(error instanceof Error ? error.message : error);
  process.exit(1);
}
