# Inference artifact formats

What a release points at, and how to produce it. Every artifact this crate loads is JSON: one schema name,
no code, no pickle, no dynamic shape. `crates/inference/src/release.rs` checks the size and sha256 against
the manifest, then refuses anything that is not the JSON it declared, so an artifact that passes the digest
check but is a serialized Python object still does not load.

Byte-level rules that apply to every artifact here:

- UTF-8, no trailing content after the top value, no duplicate object keys, nesting depth 32 or less, key
  length 64 or less (`strict_json.rs`). Duplicate keys are refused rather than resolved, because "the last
  one wins" is how a tampered file gets in.
- Floats are finite. `NaN`, `inf` and `-inf` do not parse.
- Every list has a fixed order and that order is the contract. Nothing here sorts by a hash.
- The canonical bytes of an artifact are its identity: `sha256(file bytes)` is the digest a manifest names.

## `tandem.tree-ensemble.v1`

A boosted-tree additive model over the closed feature vocabulary of `segment.rs`.

```json
{
  "schema": "tandem.tree-ensemble.v1",
  "feature_schema_version": 3,
  "features": ["human_edit_count", "human_active_ms", "agent_run_active", "focus_project_ms"],
  "classes": ["eligible_human", "routine"],
  "missing_default": [0.0, 0.0, 0.0, 0.0],
  "base": [0.1, -0.1],
  "trees": [
    {
      "kind": "oblivious",
      "splits": [{ "feature": 0, "threshold": 0.5 }, { "feature": 2, "threshold": 0.5 }],
      "leaves": [[0.0, 0.0], [-0.5, 0.5], [1.0, -1.0], [0.4, -0.4]]
    },
    {
      "kind": "binary",
      "nodes": [
        { "feature": 1, "threshold": 30000.0, "left": 1, "right": 2 },
        { "leaf": [-0.2, 0.2] },
        { "leaf": [0.3, -0.3] }
      ]
    }
  ]
}
```

Fields:

| Field | Meaning |
| --- | --- |
| `schema` | Exactly `tandem.tree-ensemble.v1`. |
| `feature_schema_version` | The schema the `features` names belong to. A segment with any other version is refused before the model runs. |
| `features` | Ordered feature names, from the closed vocabulary. `1..64` entries, no repeats. A tree refers to them by index. |
| `classes` | Ordered state-class names this model outputs. `1..6` entries, no repeats. A class the file does not name takes zero mass. |
| `missing_default` | One value per feature. The value a route uses when the segment recorded that feature as missing rather than observed. |
| `base` | One score per class: the intercept every route starts from. |
| `trees` | `1..1024` trees, evaluated in file order. |

Tree kinds:

- `oblivious`: `splits` is the route from the root down (`depth <= 12`), `leaves` holds exactly `2^depth`
  entries. The leaf index is built one bit per level, most significant first, so `slot = (slot << 1) |
  bit`.
- `binary`: `nodes` is a flat array, node `0` is the root. An internal node is
  `{ "feature", "threshold", "left", "right" }`, a leaf is `{ "leaf": [..] }`. Both children must be
  **later** indices than their parent, each node must have exactly one parent, and every node must be
  reachable from the root: those three rules make a cycle impossible to express. Evaluation is a loop over
  the array, so a deep file cannot overflow a stack.

The route rule is `value > threshold` goes right, everything else goes left. `>` and not `>=`, so a value
equal to the threshold falls left, and a missing value that defaults to `0.0` against a threshold of `0.0`
also falls left.

Evaluation, in this order and no other:

1. `score = base`
2. for each tree, in file order, `score[class] += leaf[class]` for the one leaf the route lands on
3. softmax over the declared classes: subtract the maximum score, exponentiate, accumulate the denominator
   in class order, divide
4. place each probability in its `StateClass` slot; an unnamed class stays at `0.0`
5. `Estimator` applies policy lanes, hard gates and the coverage cap, then quantizes with round-half-to-even
   to integer ppm (`estimate.rs`)

`training` metadata (loss, learning rate, feature importances, the row count that produced the weights) is
not part of this artifact. It belongs in the release manifest or a report next to it, where a reader can see
it without it becoming something the runtime has to trust.

## Exporting from an offline training run

The training environment is Python; this crate is Rust. Nothing crosses that boundary except JSON, and the
exporter is a few dozen lines rather than a library. The reference version lives with the training scripts;
this is the contract it must satisfy.

```python
import json

def oblivious(node, classes):
    if node.value is not None:                      # a leaf
        return {"leaf": [float(v) for v in node.value]}
    return {
        "feature": feature_index[node.feature],
        "threshold": float(node.threshold),
        "left": oblivious(node.left, classes),
        "right": oblivious(node.right, classes),
    }

def export(booster, feature_names, class_names, missing_defaults, base_scores):
    trees = []
    for tree in booster.trees:                      # one tree per boosting round
        nodes, _ = flatten(tree)                    # root first, children appended after their parent
        if is_oblivious(tree):
            trees.append({
                "kind": "oblivious",
                "splits": depth_order_splits(tree),  # root down, one entry per level
                "leaves": leaf_vectors_in_bit_order(tree, class_names),
            })
        else:
            trees.append({"kind": "binary", "nodes": nodes})
    return {
        "schema": "tandem.tree-ensemble.v1",
        "feature_schema_version": 3,
        "features": feature_names,                   # the closed vocabulary, no new names
        "classes": class_names,
        "missing_default": missing_defaults,
        "base": base_scores,
        "trees": trees,
    }

with open("tree-ensemble.json", "x") as handle:      # refuse to overwrite a published artifact
    json.dump(export(*arguments), handle, sort_keys=False, allow_nan=False)
```

What an exporter has to get right, and what a library export usually gets wrong:

1. **Apply the learning rate before you write the file.** CatBoost and XGBoost keep `shrinkage` outside the
   leaf values. This artifact is a plain sum of leaves, so a leaf that still carries an unapplied factor
   changes every estimate. `leaf[class] *= learning_rate`, then write.
2. **One array per class, in `classes` order.** A multiclass model's leaf is a vector; the order the
   training library used internally is not the order this file declares. Write the vector in the order of
   the `classes` list you emit, and make that list the state-class names.
3. **Emit base scores, not probabilities.** Gradient boosting works on margins. If the training run used a
   softmax objective, the `init` predictions are log-probabilities: write them into `base` and let step 3
   above do the softmax. Writing exponentials there double-counts the transform.
4. **Thresholds are the exact numbers the model used**, as JSON decimals. `float(node.threshold)` is the
   shortest round-tripping representation of the same double, which is what we want: a printed approximation
   is a different model.
5. **A binary tree's child indices must point forward.** A naive recursive dump emits a parent before its
   children but numbers nodes on the way out, which produces backwards references and a rejected file.
6. **Choose `missing_default` deliberately.** The honest choice is the median of that feature over the
   training rows that were missing it, or a sentinel that reflects what the feature means
   (`0.0` for a count or a duration, `1.0` for a flag like `task_linked`). The value is frozen in the
   artifact, so the choice is part of the release and shows up in its digest.
7. **Write bytes once.** `sort_keys=False`, `allow_nan=False`, one file, then `sha256sum` it and put that
   digest in the manifest. Re-exporting a "same" model with a different key order produces a different
   release, which is the correct outcome: the release did change.

## Manifest

A signed manifest is another stream's job; this crate reads the shape. `ReleaseManifest::parse` accepts at
most 1 MiB of JSON with these fields:

```json
{
  "schema_version": 1,
  "release": "r-2026-12-01-a",
  "state": "draft",
  "policy_id": "strict-v1",
  "engine_digest": "<64 hex>",
  "feature_digest": "<64 hex>",
  "model_digest": "<64 hex>",
  "calibration_digest": "<64 hex>",
  "policy_digest": "<64 hex>",
  "feature_schema_version": 3,
  "exporter": "python-exporter-1",
  "trained_on": "dataset-manifest-name",
  "created_at_ms": 1764000000000,
  "artifacts": [
    { "name": "human-engagement", "kind": "tree-ensemble", "digest": "<64 hex>",
      "size_bytes": 755, "format": "json_v1" }
  ]
}
```

- `engine_digest` is what `release::engine_digest()` computes from `IMPLEMENTATION_VERSION`, the quantizer
  version and the reason-code version. A runtime that could produce different numbers does not carry the
  digest of the release that was measured.
- `feature_digest` is `FeatureSchema::digest()` for the schema the release reads.
- `model_digest` is the sha256 of the tree artifact, or the hsmm artifact when the release uses one.
- `calibration_digest` is the sha256 of the calibration artifact. A release with no calibration still names
  one, because the calibration is part of what decides the figure.
- `policy_digest` names the crediting policy the release was measured under.
- `state` is `draft`, `approved`, `active` or `retired`. This crate records it and promotes nothing:
  approval and rollout are the server's decision, and a draft release is never an estimate's source.
- `artifacts[].kind` is one of `tree-ensemble`, `hsmm`, `calibration`, `feature-schema`, `policy-snapshot`,
  at most one of each.
- `artifacts[].format` is only ever `json_v1`. A file declared as `cbm`, `bin`, `pkl`, `joblib` or `onnx`
  cannot be expressed here, which is the point.
- `Slug` fields are validated lowercase identifiers, so a path or a shell fragment is refused on parse.

Loading a release is then: parse the manifest, `verify(kind, bytes)` for each artifact, hand the
`VerifiedArtifact` to the model constructor. `verify` checks the declared format, the size, the sha256, and
only then sniffs for JSON; it fails closed on every one of those, so a tampered artifact never loads.

## Calibration

`calibration.json` is a `Calibration` value (`calibrate.rs`): `schema_version`, `target`, an ordered list of
maps (`isotonic` with `thresholds` and `values`, or `temperature` with `scale`), `example_count` and
`weight_total_ms`. It has at most four maps. An isotonic block count above 4096 or a temperature outside
`[0.05, 20.0]` is refused by `Calibration::valid()`, because either one can turn a probability into a step
function.

Isotonic thresholds are the upper edge of each block, rounded up to six decimal places, and equal scores always
share a block. Both were fixed in December 2026: lookup had read one block too high, and fitting had split ties.

## Model bundle

A bundle is the folder a server loads: `manifest.json` (a manifest signed with Ed25519 under the
`tandem-model-manifest-v1` domain) and the four files it names, `model.json`, `calibration.json`, `policy.json`
and `golden.json`. `crates/research/src/bundle.rs` writes and loads it, and nothing else is read from the folder.

Loading refuses an unknown or revoked key, a changed or missing file, an extra file or a symlink, an oversized
file, another engine or feature schema, an expired policy, and a model that does not reproduce its golden
vectors. `golden.json` holds up to 512 inputs, each naming its features (null is a recorded missing value) with
the calibrated masses in parts per million.

`policy.json` (`tandem.model-policy.v1`) says which modes the model may be used for (`strict`,
`delegation_inclusive`), whether its training data was `synthetic` or `representative`, and when it expires.
How to make one: [training, serving and replaying a model](../../docs/model-pipeline.md).
