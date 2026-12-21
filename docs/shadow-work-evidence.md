# Offline decision and verification replay

A builder requests a plan change, starts a failing test, then works on paper or leaves the room. Those last two possibilities look identical to a recorder. The **synthetic research adapter** can preserve the two decisions without claiming the time between them. It doesn't change Tandem's recorder, API, official hours, or reviewer dashboard.

Run the example with already-cached build dependencies:

```sh
cargo run --locked --offline -p tandem-research --example work_evidence_intake
cargo test --locked --offline -p tandem-research --lib work_evidence
```

The example uses checked v1 event envelopes. At 60 seconds it has recorded only a plan change. At 100 seconds a matched terminal end identifies the 10-second launch as a test: the receipt is for the **launch instant**, not the 80 seconds until it failed. Both snapshots have zero measured human duration and zero eligible context window.

| Received in the fixture | What the adapter reports |
| --- | --- |
| Direct, mapped plan change or redirect | A direction point. No judgment about whether the decision was good. |
| Direct, mapped review command | A review *requested* point, not completed verification. Both voice- and switch-activated commands can express this same explicit action. |
| Human-observed terminal start, unique matching typed test/build/lint end | A check *started* point at the start, only once the end was observed. Pass, fail and interrupted have the same meaning here. Session, family, device, project and supplied run/task identities must agree. The two distinct endpoints must be ordered on the replay clock; their binding cannot cross a handoff, remap or stop. |
| Human-labeled test/build result alone, agent check, bare approval, fixed editor activity span, focus or passive playback | No qualifying action. The adapter does not infer a person's input from an outcome, time from a control, or reading from a visible page. |
| Known foreground scope switch, interruption or remap | Prevent interpolation through the broken context; no time added to the new project. |
| Lock/suspend is observed, paired resume is missing | A device-stop point; conservatively suppress evidence on **that device** up to the observation cutoff. No claim the person was away in that interval. An independent device can still supply observations. Silence by itself produces no stop point. |
| Source reports missing data without reliable interval endpoints | That family cannot attest continuous support in this finite replay. Its directly witnessed decisions remain points. Its two-record terminal matches are ambiguous because a start/end may be missing; other healthy families can still supply evidence. No backdating a gap from the diagnostic timestamp. |

The adapter accepts generated envelopes with compact, replay-local IDs only. It requires externally aligned timestamps, known provenance families and known foreground epochs. A generic launch may really have started a background check that ended after a focus switch. Without a durable link across that switch, the adapter leaves the launch unclassified rather than borrowing a later operation’s category. Re-delivery of one endpoint is harmless; distinct events that look the same at the same millisecond are ambiguous. Split recordings at reboots and remove opt-outs upstream before invoking it; the adapter rejects unsplit pauses or more than one boot on a device. A client saying `observed_interaction` is not independent proof. Missing capture capability on a particular editor, assistive interface or recorder is a coverage limit, not less work. There is no new collector, continuous human-duration sensor, or successful pilot in this patch. Tests are hand-authored counterexamples and an interval oracle, not population labels or an accuracy comparison.

Keep generated event identities consistent across mirrored fixture inputs. This adapter rejects conflicting evidence for matched operations, but is not a canonical event-ID reconciler for direct interventions. A provenance label in an unaudited fixture is not proof of a person’s involvement.
