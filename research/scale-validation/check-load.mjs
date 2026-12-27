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
  // Historical reports predate these measurements. Only new reports can exercise these gates.
  if (s.fresh_credit_probes !== undefined) {
    expect(typeof s.fresh_credit_probes === "boolean" && Number.isSafeInteger(s.credit_probes) &&
      s.credit_probes >= 0 && (!s.fresh_credit_probes || s.credit_probes > 0), "Invalid credit probe settings.");
    expect(finite(r.all_planned_ack_p95_ms) && r.all_planned_ack_p95_ms <= 250,
      "All-planned acknowledgement p95 exceeded 250 ms or was unbounded.");
    const ordinary = r.scheduled_events - (s.fresh_credit_probes ? 0 : s.credit_probes);
    expect(ordinary >= 0 && r.occurrence_to_ack?.samples === ordinary &&
      (ordinary === 0 || finite(r.occurrence_to_ack?.p95_ms)), "Live event ages omitted outcomes.");
    expect(finite(r.last_reply_to_empty_seconds) && r.last_reply_to_empty_seconds <= 30,
      "An empty queue was not observed within 30 s of the last result.");
    if (s.fresh_credit_probes) {
      expect(integer(s.cadence_seconds) && r.occurrence_to_visible?.samples === s.credit_probes &&
        finite(r.occurrence_to_visible.max_ms) && r.occurrence_to_visible.max_ms <= 30_000 &&
        r.occurrence_to_visible.max_ms >= s.cadence_seconds * 1_000,
        "A fresh edit was missing or late relative to its occurrence.");
    }
  }
  if (s.credit_probes !== undefined && s.credit_probes !== 0) {
    expect(integer(s.credit_probes) && s.credit_probes <= s.builders &&
      r.visible_credit?.samples === s.credit_probes && finite(r.visible_credit.max_ms) && r.visible_credit.max_ms <= 30_000,
      "A scheduled exact credit value was missing or late.");
    expect(r.probe_errors === 0 && r.probe_reads?.samples >= s.credit_probes &&
      finite(r.probe_reads.p95_ms) && r.probe_reads.p95_ms <= 300, "A credit read failed or read p95 exceeded 300 ms.");
  }
  if (r.scheduled_seconds !== undefined) {
    const rows = r.scheduled_seconds;
    const sum = k => rows.reduce((total, row) => total + row[k], 0);
    const fields = ["planned", "outcomes", "refused_429", "fully_acked", "acked_within_250ms"];
    expect(Array.isArray(rows) && rows.length === s.seconds &&
      rows.every(row => fields.every(k => Number.isSafeInteger(row?.[k]) && row[k] >= 0) &&
        row.outcomes <= row.planned && row.fully_acked + row.refused_429 <= row.outcomes &&
        row.acked_within_250ms <= row.fully_acked) &&
      sum("planned") === r.requests_planned && sum("outcomes") === r.requests_sent &&
      sum("refused_429") === (r.statuses?.["429"] ?? 0) && sum("fully_acked") === r.scheduled_to_ack?.samples &&
      sum("acked_within_250ms") * 100 >= r.requests_planned * 95,
      "The per-second series does not reconcile or too few scheduled requests were acknowledged within 250 ms.");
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
