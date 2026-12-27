// SPDX-License-Identifier: AGPL-3.0-only
// What a program organizer runs on the server when someone submits a project: confirm who they are, pin the hours
// as a record that will not change, separate calendar-range overlap from verified duplicate credited time, and keep what a reviewer needs.
// Node 22 and the SDK only. Run `pnpm build` first. The access token comes from the OAuth flow in server.mjs, with the
// scopes `profile:read identity:read projects:read time:read measurements:create evidence:read`.
//
//   ORGANIZER_HACKCLUB_SUBJECT=... TANDEM_BASE_URL=http://localhost:8080 TANDEM_ACCESS_TOKEN=... \
//     node examples/organizer.mjs PROJECT_ID 2026-11-01T00:00:00Z 2026-12-01T00:00:00Z SUBMISSION_ID
import { Tandem, TandemError } from '@tandem/sdk';

const [projectId, from, to, submissionId] = process.argv.slice(2);
if (!projectId || !from || !to || !submissionId) {
  console.error('usage: organizer.mjs PROJECT_ID FROM TO SUBMISSION_ID');
  process.exit(2);
}
const baseUrl = process.env.TANDEM_BASE_URL;
const accessToken = process.env.TANDEM_ACCESS_TOKEN;
// Set from your own authenticated server session. Never copy this from a submission or the Tandem response.
const expectedSubject = process.env.ORGANIZER_HACKCLUB_SUBJECT;
if (!expectedSubject?.trim()) throw new Error('Sign the submitter in with Hack Club first.');
if (!baseUrl || !accessToken) throw new Error('TANDEM_BASE_URL and TANDEM_ACCESS_TOKEN are required');

// Policies your program accepts. A figure under any other policy is refused, never converted.
const ACCEPTED_POLICIES = new Set(['strict-v5']);
// This example never compares allocations. Overlapping date windows are not evidence of duplicate work.
const tandem = new Tandem({ baseUrl, accessToken });

try {
  const me = await tandem.me.get();
  // Hack Club's own ID of the account, present only when the member allowed `identity:read`. Match it to the person
  // you signed in with Hack Club. A handle is not an identity: members can change theirs.
  const hackClubId = me.hackclub?.subject ?? null;
  if (!hackClubId) throw new Error('This member has not linked Hack Club, or has not allowed identity:read.');
  if (hackClubId !== expectedSubject) throw new Error('The signed-in accounts do not match.');
  if (me.hackclub.ysws_eligible === false) throw new Error('Hack Club says this account is not eligible.');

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
  if (pinned.project_id?.toLowerCase() !== projectId.toLowerCase() || pinned.revision !== live.revision ||
      pinned.from_ms !== Date.parse(from) || pinned.to_ms !== Date.parse(to) ||
      pinned.total_milliseconds !== live.total_milliseconds || pinned.policy_digest !== live.policy_digest ||
      pinned.policy_id !== live.policy_id || pinned.provisional || pinned.total_seconds === null ||
      !Number.isSafeInteger(pinned.total_milliseconds) || pinned.total_milliseconds < 0 ||
      Math.floor(pinned.total_milliseconds / 1000) !== pinned.total_seconds) {
    throw new Error('The pinned measurement needs a fresh, compatible read.');
  }
  const evidence = await tandem.evidence.summary({ measurementId: pinned.id });

  // Keep this with the submission. Reviewers read it, and the pinned record keeps the same figure for 90 days.
  console.log(
    JSON.stringify(
      {
        submission: submissionId,
        overlapStatus: 'not_checked',
        tandem_member: me.id,
        hack_club_id: hackClubId,
        measurement: { id: pinned.id, project_id: pinned.project_id, from_ms: pinned.from_ms, to_ms: pinned.to_ms,
          total_milliseconds: pinned.total_milliseconds, total_seconds: pinned.total_seconds, policy_id: pinned.policy_id, revision: pinned.revision, expires_at: pinned.expires_at },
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
