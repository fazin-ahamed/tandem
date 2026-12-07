# The incremental inference proposal, measured

On 7 December 2026 a proposal asked for incremental tree scoring, a threshold-crossing scheduler and checkpointed
recalculation. This records what was measured against it and what was done. Machine: i5-12400F, release build.

| Proposal | Measured here | Decision |
|---|---|---|
| Model update under 20 us | The existing evaluator (`crates/inference/src/tree.rs`), 22 features, 6 classes, depth 4: 1.7 us at 64 trees, 3.5 us at 128, 14 us at 512 | Already met. No incremental scorer built |
| Incremental tree scoring | The attached C benchmark reproduces its exact parity here, 2.3x to 3.1x over full evaluation of changed inputs | Not built. It would save under 2 us per event for a model that does not exist yet, and needs integer leaves to stay exact |
| Scheduler that wakes only at threshold crossings | Tandem never polls: both engines work on intervals between events | Not built. There is no per-second inference to remove |
| Stop recomputing whole histories | The cost was mostly quadratic scans, not the full read. See [capacity](capacity.md) | Scans fixed. Checkpoints still open |
| Train a small model, distil a teacher | No labelled sessions exist | Blocked on data. No accuracy claim is possible |

Revisit the scorer when a signed model exists and a profile shows evaluation is a real share of a recalculation. The
proposal's polling comparisons (for example 19x) are against a design Tandem does not use.
