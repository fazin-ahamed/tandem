// SPDX-License-Identifier: AGPL-3.0-only
// Read one bounded-local report. This can pass ingest only, not all-app capacity.
import fs from "node:fs";
import { pathToFileURL } from "node:url";

export function evaluate(report) {
  const r = report ?? {}, s = r.settings ?? {}, failures = [];
  const expect = (yes, reason) => { if (!yes) failures.push(reason); };
  const integer = n => Number.isSafeInteger(n) && n > 0;
  const finite = n => Number.isFinite(n) && n >= 0;
  expect(s.bounded_local === true && integer(s.builders) && integer(s.seconds), "Not a bounded measured workload.");
  expect(integer(r.requests_planned) && integer(r.scheduled_events), "No positive offered workload.");
  expect(r.durable_ids_match === true, "Durable event identities differ or were not verified.");
  expect(r.accounting_matches === true && r.incomplete_driver_tasks === 0 && r.senders_with_ack_row_mismatch === 0,
    "Driver or per-member acknowledged/database counts did not reconcile.");
  expect([r.planned_senders, r.distinct_senders, r.fully_acknowledged_senders, r.distinct_durable_senders].every(x => x === s.builders),
    "Not every configured member sent, fully acknowledged and persisted the planned work.");
  expect(r.requests_sent === r.requests_planned && r.statuses?.["202"] === r.requests_planned && Object.keys(r.statuses ?? {}).length === 1,
    "Not every offered request completed with HTTP 202.");
  expect([r.submitted_events, r.accepted_events, r.durable_new_event_rows].every(x => x === r.scheduled_events),
    "Submitted, acknowledged or database row totals differ from offered work.");
  for (const k of ["ingest", "scheduled_to_ack", "scheduled_to_reply"]) {
    expect(r[k]?.samples === r.requests_planned && finite(r[k]?.p95_ms), k + " omitted outcomes.");
  }
  expect(finite(r.scheduled_to_ack?.p95_ms) && r.scheduled_to_ack.p95_ms <= 250, "Scheduled-to-ack p95 exceeded 250 ms or was unavailable.");
  expect(finite(r.ingest?.p95_ms) && r.ingest.p95_ms <= 250, "Dispatch-to-reply p95 exceeded 250 ms or was unavailable.");
  if (s.credit_probes !== undefined && s.credit_probes !== 0) {
    expect(integer(s.credit_probes) && s.credit_probes <= s.builders &&
      r.visible_credit?.samples === s.credit_probes && finite(r.visible_credit.max_ms) && r.visible_credit.max_ms <= 30_000,
      "A scheduled exact credit value was missing or late.");
    expect(r.probe_errors === 0 && r.probe_reads?.samples >= s.credit_probes &&
      finite(r.probe_reads.p95_ms) && r.probe_reads.p95_ms <= 300, "A credit read failed or read p95 exceeded 300 ms.");
  }
  const slots = Math.floor(s.seconds / 2), q = r.queue_samples;
  expect(Number.isSafeInteger(slots) && slots >= 1 && r.samples_missed === 0 && Array.isArray(q) && q.length === slots &&
    q.every((v, i) => v.planned_second === (i + 1) * 2 && finite(v.due_members) && finite(v.oldest_due_ms)) &&
    r.oldest_due?.samples === slots && finite(r.backlog_at_end), "The queue sample series is incomplete.");
  expect(finite(r.oldest_due?.p95_ms) && r.oldest_due.p95_ms <= 30_000, "Due-queue age p95 exceeded 30 s or was unavailable.");
  expect(finite(r.drain_seconds) && r.drain_seconds <= 30, "The post-load queue did not empty within 30 s.");
  return { bounded_ingest_gate: failures.length === 0 ? "pass" : "fail", failures,
    whole_app_capacity: "not established: stable queue over repeated runs, visible updates, hot reads, sockets, recovery and budget are separate" };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const result = evaluate(JSON.parse(fs.readFileSync(process.argv[2], "utf8")));
    process.stdout.write(JSON.stringify(result, null, 2) + "\n");
    process.exitCode = result.failures.length ? 1 : 0;
  } catch {
    process.stderr.write("Usage: node check-load.mjs <local-report.json>\n");
    process.exitCode = 2;
  }
}
