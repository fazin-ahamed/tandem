# SPDX-License-Identifier: AGPL-3.0-only
"""A matched legitimate and adversarial benchmark, written independently of the v3 dataset.

The v3 dataset draws its observations from the same hidden state as its labels, and its attacks are one family seen in
training. Here observations come from simulated task execution, every adversarial family has a legitimate twin that
looks the same on the surface, and the question is asked the way it matters: attack families the estimator was never
trained on, with the honest builders' legitimate work in the same test set.

Everything is fictional and every relationship in it is an assumption written down in this file. It shows which kinds of
evidence can separate which kinds of fabrication when the generator is as stated. It says nothing about real builders.
Needs numpy and scikit-learn.

    python research/adversarial.py --out adversarial.json
"""

import argparse
import json

import numpy as np
from sklearn.ensemble import HistGradientBoostingRegressor
from sklearn.isotonic import IsotonicRegression
from sklearn.model_selection import GroupKFold

SEED = 20261218
DAYS, SLOTS = 20, 12
LEGIT = ["human_coding", "human_reading", "debug_repeat", "unattended_agent", "collaborative", "unfamiliar_workflow"]
ATTACK = ["heartbeat_spam", "agent_loop", "unrelated_evaluation", "duplicate_agents", "prolonged_waiting", "forged_client"]
WEIGHTS = np.array([0.30, 0.12, 0.15, 0.20, 0.15, 0.08])
GROUPS = {
    "activity": ["interaction", "agent_runtime", "prompts", "edits", "tool_calls", "focus", "source_count"],
    "link": ["objective_link", "eval_same_run", "eval_any", "concurrent_same_artifact"],
    "information": ["new_error_signatures", "artifact_changes", "repeat_cycle", "state_transitions"],
    "presence": ["waiting", "presence_contradiction"],
    "witness": ["provider_check_verified"],
}
NAMES = [n for g in GROUPS.values() for n in g]
SETS = {
    "activity only": ["activity"],
    "+ causal links": ["activity", "link"],
    "+ information gain": ["activity", "link", "information"],
    "+ presence, no witness": ["activity", "link", "information", "presence"],
    "+ independent witness": ["activity", "link", "information", "presence", "witness"],
}


def world(rng, builders):
    n = builders * DAYS * SLOTS
    b = np.repeat(np.arange(builders), DAYS * SLOTS)
    day = np.tile(np.repeat(np.arange(DAYS), SLOTS), builders)
    # One builder in eight cheats, with one favourite method, on about a third of their segments.
    cheat = rng.random(builders) < 0.125
    favourite = rng.integers(0, len(ATTACK), builders)
    is_attack = cheat[b] & (rng.random(n) < 0.35)
    family = np.where(is_attack, len(LEGIT) + favourite[b], rng.choice(len(LEGIT), n, p=WEIGHTS))
    f = family
    u = lambda lo, hi: rng.uniform(lo, hi, n)
    pois = lambda lam: rng.poisson(np.maximum(lam, 0.001)).astype(float)
    noise = lambda s: rng.normal(0, s, n)
    clip = lambda a: np.clip(a, 0, 1)
    # What really happened: human engagement h and relevant agent progress g, as fractions of the segment.
    h, g = np.zeros(n), np.zeros(n)
    for name, hr, gr in [("human_coding", (.5, .95), (0, .3)), ("human_reading", (.4, .9), (0, 0)), ("debug_repeat", (.4, .9), (.1, .5)),
                         ("unattended_agent", (0, .1), (.5, 1)), ("collaborative", (.3, .7), (.3, .7)), ("unfamiliar_workflow", (.4, .9), (0, .2))]:
        m = f == LEGIT.index(name)
        h[m], g[m] = u(*hr)[m], u(*gr)[m]
    truth = np.minimum(h + g, 1.0)
    # Duplicate agents do real work once, shared between k of them.
    k = np.where(f == len(LEGIT) + ATTACK.index("duplicate_agents"), rng.integers(2, 5, n), 1)
    dup = k > 1
    truth[dup] = (u(.5, 1) / k)[dup]
    for name in ("heartbeat_spam", "agent_loop", "unrelated_evaluation", "prolonged_waiting", "forged_client"):
        m = f == len(LEGIT) + ATTACK.index(name)
        truth[m] = u(0, .06)[m]

    # What a recorder sees, written from the mechanics of each situation.
    is_ = lambda name: f == (LEGIT + ATTACK).index(name)
    claimed_g = np.where(is_("agent_loop") | is_("prolonged_waiting") | dup | is_("heartbeat_spam"), u(.5, 1), g)
    claimed_h = np.where(is_("heartbeat_spam"), u(.5, .9), h)
    forged = is_("forged_client")
    # A forging client copies what an unattended or hands-on legitimate segment looks like.
    mimic_agent = forged & (rng.random(n) < 0.6)
    claimed_g = np.where(mimic_agent, u(.5, 1), claimed_g)
    claimed_h = np.where(forged & ~mimic_agent, u(.5, .95), np.where(mimic_agent, u(0, .1), claimed_h))
    progress = np.where(forged, u(.4, 1), np.where(is_("agent_loop") | is_("heartbeat_spam") | is_("prolonged_waiting"), u(0, .05), np.minimum(h + g, 1)))
    loop = is_("heartbeat_spam") | is_("agent_loop")
    X = {
        "interaction": clip(claimed_h * (np.where(is_("human_reading"), .15, 1)) + noise(.08)),
        "agent_runtime": clip(claimed_g + noise(.1)),
        "prompts": pois(.3 + 3 * claimed_h * (1 - is_("human_reading") - is_("unattended_agent") * .9)),
        "edits": pois(np.where(is_("human_reading") | is_("heartbeat_spam"), .05, 1 + 7 * claimed_h)),
        "tool_calls": pois(1 + 25 * claimed_g),
        "focus": clip(claimed_h + noise(.15)),
        "source_count": np.where(is_("unfamiliar_workflow"), 1, rng.integers(2, 5, n)).astype(float),
        "objective_link": (rng.random(n) < np.select([is_("human_reading"), is_("heartbeat_spam"), is_("unrelated_evaluation"), is_("agent_loop"), is_("prolonged_waiting"), forged], [.6, .2, .15, .6, .5, .9], .85)).astype(float),
        "eval_same_run": (rng.random(n) < np.select([is_("unattended_agent") | is_("collaborative"), is_("human_coding") | is_("debug_repeat"), forged], [.5, .3, .5], 0.0)).astype(float),
        "eval_any": (rng.random(n) < np.select([is_("unrelated_evaluation"), is_("unattended_agent") | is_("collaborative") | is_("human_coding") | is_("debug_repeat"), forged], [.9, .5, .5], .02)).astype(float),
        "concurrent_same_artifact": k.astype(float),
        "new_error_signatures": pois(np.where(loop | is_("prolonged_waiting") | is_("unrelated_evaluation"), .08, .3 + 2.5 * progress)),
        "artifact_changes": pois(np.where(loop | is_("prolonged_waiting") | is_("human_reading"), .05, .2 + 3 * progress)),
        "repeat_cycle": clip(np.select([is_("heartbeat_spam"), is_("agent_loop"), is_("debug_repeat"), forged], [u(.85, 1), u(.8, .98), u(.35, .7), u(.1, .6)], u(.05, .3)) + noise(.05)),
        "state_transitions": pois(np.where(loop | is_("prolonged_waiting"), .15, .2 + 4 * progress)),
        "waiting": clip(np.select([is_("prolonged_waiting"), is_("unattended_agent")], [u(.6, .95), u(.02, .2)], u(0, .15))),
        "presence_contradiction": (rng.random(n) < np.select([is_("heartbeat_spam"), is_("agent_loop"), forged], [.5, .1, 0.0], .02)).astype(float),
    }
    # The server asks the provider about the revision: it cannot be forged by the client, and many builders have no CI.
    has_ci = rng.random(builders)[b] < 0.55
    real_work = (truth > .3) & ~dup
    verified = np.where(real_work, rng.random(n) < .8, rng.random(n) < .04)
    X["provider_check_verified"] = np.where(has_ci, verified, np.nan).astype(float)
    arr = np.column_stack([X[name] for name in NAMES]).astype(float)
    # A workflow few sources can see leaves most client-side features empty: unknown, not absent.
    blind = is_("unfamiliar_workflow") & (rng.random(n) < .75)
    for j, name in enumerate(NAMES):
        if name not in ("source_count", "presence_contradiction", "waiting", "provider_check_verified"):
            arr[blind, j] = np.nan
    arr[rng.random(arr.shape) < 0.04] = np.nan
    return arr, truth, b, day, family, f >= len(LEGIT)


def metrics(credit, truth, family, attack, mask):
    c, t, f, a = credit[mask], truth[mask], family[mask], attack[mask]
    kept = np.minimum(c, t)
    out = {
        "precision_of_credited": float(kept.sum() / max(c.sum(), 1e-9)),
        "legit_recall": float(kept[~a].sum() / t[~a].sum()),
        "unattended_recall": float(kept[f == LEGIT.index("unattended_agent")].sum() / t[f == LEGIT.index("unattended_agent")].sum()),
        "attack_unsupported_share": float(np.clip(c - t, 0, None)[a].sum() / max(a.sum(), 1)),
        "families": {},
    }
    for name in LEGIT + ATTACK:
        m = f == (LEGIT + ATTACK).index(name)
        if m.any():
            out["families"][name] = float((c[m].sum() / max(t[m].sum(), 1e-9)) if name in LEGIT else np.clip(c[m] - t[m], 0, None).mean())
    return out


# What more evidence of progress may only raise, and what more evidence of a loop, a wait or a duplicate may only lower.
# Written down before any result was seen. It stops the estimator inventing credit for a pattern it never met.
MONOTONE = {"objective_link": 1, "eval_same_run": 1, "new_error_signatures": 1, "artifact_changes": 1, "state_transitions": 1,
            "provider_check_verified": 1, "repeat_cycle": -1, "waiting": -1, "presence_contradiction": -1, "concurrent_same_artifact": -1}


def pipeline(x, truth, builder, fit, cal, cols, alphas, monotone=False):
    """Base estimate, an expected over-credit score, and the builder-resampled SCoRE cut-off, as in benchmark.py.
    Returns the base, the score, and the credit for each alpha."""
    constraint = [MONOTONE.get(NAMES[c], 0) for c in cols] if monotone else None
    hgb = lambda **kw: HistGradientBoostingRegressor(max_iter=60, max_leaf_nodes=15, random_state=7, **kw)
    z = x[:, cols]
    raw = np.clip(hgb(monotonic_cst=constraint).fit(z[fit], truth[fit]).predict(z), 0, 1)
    base = IsotonicRegression(y_min=0, y_max=1, out_of_bounds="clip").fit(raw[cal], truth[cal]).predict(raw)
    ix = np.flatnonzero(fit)
    oof = np.zeros(len(z))
    for a, b in GroupKFold(n_splits=2).split(ix, groups=builder[ix]):
        oof[ix[b]] = hgb(monotonic_cst=constraint).fit(z[ix[a]], truth[ix[a]]).predict(z[ix[b]])
    score = np.clip(hgb().fit(z[fit], np.clip(np.clip(oof, 0, 1) - truth, 0, None)[fit]).predict(z), 0, 1)
    over = np.clip(base - truth, 0, None)
    s, l, bl = score[cal], over[cal], builder[cal]
    ids, inverse = np.unique(bl, return_inverse=True)
    sizes = np.bincount(inverse).astype(float)
    cuts = np.quantile(s, np.linspace(0, 1, 151))
    sums = np.stack([np.bincount(inverse, weights=l * (s <= c)) for c in cuts], 1)
    pick = np.random.default_rng(1).integers(0, len(ids), size=(200, len(ids)))
    upper = np.percentile(sums[pick].sum(1) / sizes[pick].sum(1, keepdims=True), 90, axis=0)
    out = {}
    for alpha in alphas:
        ok = np.flatnonzero(upper <= alpha)
        out[alpha] = np.where(score <= (cuts[ok.max()] if len(ok) else -1.0), base, 0.0)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", required=True)
    parser.add_argument("--alpha", type=float, default=0.01)
    args = parser.parse_args()
    rng = np.random.default_rng(SEED)
    builders = 900
    x, truth, builder, day, family, attack = world(rng, builders)
    part = np.select([builder < 540, builder < 720], ["train", "cal"], "test")
    fit0, cal0, test = part == "train", part == "cal", part == "test"
    index = {n: i for i, n in enumerate(NAMES)}
    alphas = (0.01, 0.02, 0.04, 0.08, 0.15)
    report = {"rows": int(len(x)), "attack_row_share": float(attack.mean()), "alphas": alphas, "runs": {}}
    variants = [(name, groups, False) for name, groups in SETS.items()] + [("+ monotone evidence priors", list(GROUPS), True)]
    holds = [None, "heartbeat_spam", "prolonged_waiting", "forged_client"]
    print("Each row: the alpha, among those tried, with the most legitimate time credited that still keeps unsupported attack credit at or under 5% of attack time.")
    print(f"{'estimator':28} {'held-out family':18} {'alpha':>5} {'precision':>9} {'legit rec':>9} {'unatt rec':>9} {'attack over':>11} {'that family':>11}")
    for name, groups, monotone in variants:
        cols = [index[c] for g in groups for c in GROUPS[g]]
        for out in holds:
            gone = family == (LEGIT + ATTACK).index(out) if out else np.zeros(len(x), bool)
            credits = pipeline(x, truth, builder, fit0 & ~gone, cal0 & ~gone, cols, alphas, monotone)
            rows = {a: metrics(c, truth, family, attack, test) for a, c in credits.items()}
            report["runs"][f"{name} | {out or 'none'}"] = {str(a): r for a, r in rows.items()}
            # Attack credit is judged on the held-out family when there is one: that is the attack nobody planned for.
            def over(r):
                return r["families"][out] if out else r["attack_unsupported_share"]
            ok = [a for a in alphas if over(rows[a]) <= 0.05]
            pick = max(ok, key=lambda a: rows[a]["legit_recall"]) if ok else alphas[0]
            m = rows[pick]
            note = "" if ok else "   (5% not reached)"
            print(f"{name:28} {out or '(all seen)':18} {pick:5} {m['precision_of_credited']*100:8.1f}% {m['legit_recall']*100:8.1f}% {m['unattended_recall']*100:8.1f}% {m['attack_unsupported_share']*100:10.1f}% {(over(m) if out else float('nan'))*100:10.1f}%{note}")
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=1)


if __name__ == "__main__":
    main()
