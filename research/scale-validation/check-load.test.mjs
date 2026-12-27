// SPDX-License-Identifier: AGPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { evaluate } from "./check-load.mjs";

const good = () => ({
  settings: { bounded_local: true, builders: 2, seconds: 10 }, accounting_matches: true, durable_ids_match: true,
  incomplete_driver_tasks: 0, senders_with_ack_row_mismatch: 0, planned_senders: 2, distinct_senders: 2,
  fully_acknowledged_senders: 2, distinct_durable_senders: 2, requests_planned: 2, requests_sent: 2,
  statuses: {202: 2}, scheduled_events: 3, submitted_events: 3, accepted_events: 3, durable_new_event_rows: 3,
  ingest: {samples: 2, p95_ms: 5}, scheduled_to_ack: {samples: 2, p95_ms: 8}, scheduled_to_reply: {samples: 2, p95_ms: 8},
  queue_samples: Array.from({length: 5}, (_,i) => ({planned_second: 2*(i+1), due_members: 0, oldest_due_ms: 0})),
  oldest_due: {samples: 5, p95_ms: 0}, samples_missed: 0, backlog_at_end: 0, drain_seconds: 3
});
test("complete stage is not a whole-app pass", () => {
  const x = evaluate(good()); assert.equal(x.bounded_ingest_gate, "pass"); assert.match(x.whole_app_capacity, /not established/);
});
for (const [description, mutate] of [
  ["replaced event despite equal counts", r => r.durable_ids_match = false],
  ["missing identity comparison", r => delete r.durable_ids_match],
  ["incomplete participation", r => r.fully_acknowledged_senders--],
  ["unpersisted row under a 202", r => r.durable_new_event_rows--],
  ["apparently fast responses after omission", r => r.scheduled_to_ack.samples--],
  ["client startup delay", r => r.scheduled_to_ack.p95_ms = 299],
  ["missed due-queue sample", r => r.queue_samples[3].oldest_due_ms = null],
  ["no drain observation", r => r.drain_seconds = null],
  ["ambiguous statuses", r => r.statuses["429"] = 1],
]) {
  test(description + " cannot pass", () => { const r = good(); mutate(r); assert.equal(evaluate(r).bounded_ingest_gate,"fail"); });
}

test("visible credit requires every exact value and timely reads", () => {
  const r = good();
  r.settings.credit_probes = 2;
  r.visible_credit = { samples: 2, max_ms: 30000 };
  r.probe_errors = 0;
  r.probe_reads = { samples: 5, p95_ms: 300 };
  assert.equal(evaluate(r).bounded_ingest_gate, "pass");
  for (const change of [{ visible_credit: { samples: 1, max_ms: 1 } },
    { visible_credit: { samples: 2, max_ms: 30001 } }, { probe_errors: 1 },
    { probe_reads: { samples: 5, p95_ms: 301 } }]) {
    assert.equal(evaluate({ ...r, ...change }).bounded_ingest_gate, "fail");
  }
});

test("an on-time upload does not imply on-time visible credit from occurrence", () => {
  const r = good();
  Object.assign(r.settings, { fresh_credit_probes: true, cadence_seconds: 10, credit_probes: 2 });
  Object.assign(r, {
    visible_credit: { samples: 2, max_ms: 20_000 },
    occurrence_to_visible: { samples: 2, max_ms: 30_000 },
    occurrence_to_ack: { samples: 3, p95_ms: 10_008 },
    all_planned_ack_p95_ms: 8,
    last_reply_to_empty_seconds: 30,
    probe_errors: 0, probe_reads: { samples: 5, p95_ms: 300 },
  });
  assert.equal(evaluate(r).bounded_ingest_gate, "pass");
  for (const change of [
    { occurrence_to_visible: { samples: 2, max_ms: 30_001 } },
    { occurrence_to_visible: { samples: 1, max_ms: 30_000 } },
    { occurrence_to_ack: { samples: 2, p95_ms: 10_008 } },
    { all_planned_ack_p95_ms: null },
    { last_reply_to_empty_seconds: 30.001 },
  ]) {
    assert.equal(evaluate({ ...r, ...change }).bounded_ingest_gate, "fail");
  }
  // In correction mode the two backdated edits are intentionally excluded.
  r.settings.fresh_credit_probes = false;
  r.occurrence_to_visible = null;
  r.occurrence_to_ack.samples = 1;
  assert.equal(evaluate(r).bounded_ingest_gate, "pass");
});

test("per-second outcomes must cover all originally scheduled slots", () => {
  const r = good();
  r.scheduled_seconds = Array.from({ length: 10 }, (_, i) => {
    const planned = Number(i % 5 === 0);
    return { planned, outcomes: planned, refused_429: 0, fully_acked: planned, acked_within_250ms: planned };
  });
  assert.equal(evaluate(r).bounded_ingest_gate, "pass");
  for (const key of ["planned", "outcomes", "fully_acked", "acked_within_250ms"]) {
    const broken = structuredClone(r);
    broken.scheduled_seconds[5][key] = 0;
    assert.equal(evaluate(broken).bounded_ingest_gate, "fail");
  }
  r.scheduled_seconds.pop();
  assert.equal(evaluate(r).bounded_ingest_gate, "fail");
});
