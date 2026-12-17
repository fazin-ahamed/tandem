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
    return arr, truth, b, day, family, f >= len(LEGIT), has_ci


def metrics(credit, truth, family, attack, mask, builder=None, task=None):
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
    # Worst group: the legitimate family that loses most, and the attack family that gets through most.
    out["worst_legit_family_recall"] = min(out["families"][n] for n in LEGIT)
    out["worst_attack_family_credit"] = max(out["families"][n] for n in ATTACK)
    if builder is not None:
        over = np.clip(c - t, 0, None)
        for key, ids in (("builder", builder[mask]), ("task", task[mask])):
            sums, counts = {}, {}
            for i, o, att in zip(ids, over, a):
                if att:
                    sums[i], counts[i] = sums.get(i, 0.0) + o, counts.get(i, 0) + 1
            if sums:
                out[f"{key}_attack_over_p95"] = float(np.percentile([sums[i] / counts[i] for i in sums], 95))
    return out


# What more evidence of progress may only raise, and what more evidence of a loop, a wait or a duplicate may only lower.
# Written down before any result was seen. It stops the estimator inventing credit for a pattern it never met.
MONOTONE = {"objective_link": 1, "eval_same_run": 1, "new_error_signatures": 1, "artifact_changes": 1, "state_transitions": 1,
            "provider_check_verified": 1, "repeat_cycle": -1, "waiting": -1, "presence_contradiction": -1, "concurrent_same_artifact": -1}


# Evidence strength, fixed in advance and not fitted: what each kind of observation can establish at most.
# Heartbeats report activity, OS signals report interaction, agent events report execution, artifact transitions report a
# change in project state, a same-run evaluation relates execution to assessment, a provider event is corroboration from
# outside the client. Equivalent repeated observations saturate: E(n) = q * (1 - exp(-n / TAU)). Kinds combine as a
# noisy-or, so a thousand weak observations cannot add up to one strong independent one.
TAU = 5.0
LEDGER = [  # (column, quality, how many observations a unit of the column stands for, repeat discount applies)
    ("interaction", .15, 10, False), ("focus", .25, 10, False), ("edits", .25, 1, False), ("prompts", .25, 1, False),
    ("tool_calls", .25, 1, False), ("objective_link", .30, 3, False),
    ("artifact_changes", .60, 1, True), ("state_transitions", .60, 1, True), ("new_error_signatures", .60, 1, True),
    ("eval_same_run", .80, 3, False), ("provider_check_verified", .95, 3, False),
]


# Which origin each kind of evidence shares. Everything the client reports about itself is one origin, whatever it is
# called, because one compromised client reports all of it. Only the provider is independent of the client.
ORIGIN = {name: "client" for name, *_ in LEDGER}
ORIGIN["provider_check_verified"] = "provider"


def ledger(x, cols, tau=TAU, quality=None, combine="noisy", blind="zero"):
    """Evidence confidence in [0, 1].
    combine: noisy (every kind independent), origin (kinds that share an origin combine by their strongest term, and only
    different origins combine as independent witnesses).
    blind: how a column that was not observed is read. zero: it adds nothing. A row where most client counters are missing
    is a workflow few sources can see (unavailable), not one with no evidence (unsupported), so with blind=middle it takes
    the population's middle confidence instead of zero."""
    have = {NAMES[c]: j for j, c in enumerate(cols)}
    repeat = np.nan_to_num(x[:, have["repeat_cycle"]]) if "repeat_cycle" in have else np.zeros(len(x))
    terms = {}
    for name, q, scale, discounted in LEDGER:
        if name not in have:
            continue
        n = np.nan_to_num(x[:, have[name]]) * scale
        if discounted:
            n = n * (1 - repeat)
        terms[name] = (quality or {}).get(name, q) * (1 - np.exp(-n / tau))
    if combine == "origin":
        by = {}
        for name, t in terms.items():
            by[ORIGIN[name]] = np.maximum(by.get(ORIGIN[name], 0), t)
        parts = list(by.values())
    else:
        parts = list(terms.values())
    keep = np.ones(len(x))
    for t in parts:
        keep *= 1 - t
    confidence = 1 - keep
    if blind == "middle":
        client = [have[n] for n in terms if ORIGIN[n] == "client" and n not in ("provider_check_verified",)]
        missing = np.isnan(x[:, client]).mean(1) > .7 if client else np.zeros(len(x), bool)
        confidence = np.where(missing, np.nanmedian(np.where(missing, np.nan, confidence)), confidence)
    if "presence_contradiction" in have:
        # Contradictory evidence widens uncertainty: it pulls confidence down, and absence of it changes nothing.
        confidence = confidence * (1 - .5 * np.nan_to_num(x[:, have["presence_contradiction"]]))
    return confidence


def make_estimator(kind, x, truth, builder, fit, cal, cols, alphas, monotone=False, options=None):
    """Base estimate, an expected over-credit score, and the builder-resampled SCoRE cut-off, as in benchmark.py.
    `kind`: tree (one boosted tree), capped (the lower of a tree on activity and a tree on state evidence, so activity
    alone cannot raise credit above what state evidence supports), ledger (saturating evidence confidence, one isotonic map).
    Returns a function crediting any rows at each alpha, so an attacker can be run against the finished policy."""
    constraint = [MONOTONE.get(NAMES[c], 0) for c in cols] if monotone else None
    hgb = lambda **kw: HistGradientBoostingRegressor(max_iter=60, max_leaf_nodes=15, random_state=7, **kw)
    names = [NAMES[c] for c in cols]
    activity = [j for j, n in enumerate(names) if n in GROUPS["activity"]]
    state = [j for j, n in enumerate(names) if n not in GROUPS["activity"]]
    two = kind == "capped" and state and activity

    def fit_raw(rows):
        if kind == "ledger":
            iso = IsotonicRegression(y_min=0, y_max=1, out_of_bounds="clip").fit(ledger(x[rows][:, cols], cols, **(options or {})), truth[rows])
            return lambda z: iso.predict(ledger(z, cols, **(options or {})))
        if two:
            ta = hgb().fit(x[rows][:, cols][:, activity], truth[rows])
            ts = hgb().fit(x[rows][:, cols][:, state], truth[rows])
            return lambda z: np.minimum(ta.predict(z[:, activity]), ts.predict(z[:, state]))
        tree = hgb(monotonic_cst=constraint).fit(x[rows][:, cols], truth[rows])
        return lambda z: tree.predict(z)

    z = x[:, cols]
    raw_fn = fit_raw(fit)
    raw = np.clip(raw_fn(z), 0, 1)
    calibrate = IsotonicRegression(y_min=0, y_max=1, out_of_bounds="clip").fit(raw[cal], truth[cal])
    base_fn = lambda zz: calibrate.predict(np.clip(raw_fn(zz), 0, 1))
    base = base_fn(z)
    ix = np.flatnonzero(fit)
    oof = np.zeros(len(z))
    for a, b in GroupKFold(n_splits=2).split(ix, groups=builder[ix]):
        mask = np.zeros(len(z), bool)
        mask[ix[a]] = True
        oof[ix[b]] = fit_raw(mask)(z[ix[b]])
    score_tree = hgb().fit(z[fit], np.clip(np.clip(oof, 0, 1) - truth, 0, None)[fit])
    score = np.clip(score_tree.predict(z), 0, 1)
    over = np.clip(base - truth, 0, None)
    s, l, bl = score[cal], over[cal], builder[cal]
    ids, inverse = np.unique(bl, return_inverse=True)
    sizes = np.bincount(inverse).astype(float)
    cuts = np.quantile(s, np.linspace(0, 1, 151))
    sums = np.stack([np.bincount(inverse, weights=l * (s <= c)) for c in cuts], 1)
    pick = np.random.default_rng(1).integers(0, len(ids), size=(200, len(ids)))
    upper = np.percentile(sums[pick].sum(1) / sizes[pick].sum(1, keepdims=True), 90, axis=0)
    cut = {}
    for alpha in alphas:
        ok = np.flatnonzero(upper <= alpha)
        cut[alpha] = cuts[ok.max()] if len(ok) else -1.0

    def credit(rows, alpha=None):
        zz = rows[:, cols]
        b, sc = base_fn(zz), np.clip(score_tree.predict(zz), 0, 1)
        return {a: np.where(sc <= cut[a], b, 0.0) for a in alphas} if alpha is None else np.where(sc <= cut[alpha], b, 0.0)

    return credit


# What the client can forge. The provider witness and the server's own count of concurrent runs cannot be.
FORGEABLE = [n for n in NAMES if n not in ("provider_check_verified", "concurrent_same_artifact", "source_count")]


def adaptive_attacker(credit, x, rows, legit_pool, budget, rng):
    """A policy-aware attacker: a fixed number of probes of the finished policy per segment, each setting one forgeable
    counter to a value seen on legitimate work and keeping the change only if the credit went up. It knows the policy only
    through its answers, never the model or the labels."""
    cur = x[rows].copy()
    got = credit(cur)
    cols = [NAMES.index(n) for n in FORGEABLE]
    for _ in range(budget):
        try_ = cur.copy()
        j = rng.choice(cols, len(cur))
        donor = legit_pool[rng.integers(0, len(legit_pool), len(cur))]
        try_[np.arange(len(cur)), j] = donor[np.arange(len(cur)), j]
        c = credit(try_)
        better = c > got
        cur[better], got[better] = try_[better], c[better]
    return got


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    rng = np.random.default_rng(SEED)
    builders = 900
    x, truth, builder, day, family, attack, has_ci = world(rng, builders)
    task = builder * DAYS * 3 + day * 3 + (np.arange(len(x)) % SLOTS) // 4
    part = np.select([builder < 540, builder < 720], ["train", "cal"], "test")
    fit0, cal0, test = part == "train", part == "cal", part == "test"
    index = {n: i for i, n in enumerate(NAMES)}
    alphas = (0.01, 0.02, 0.04, 0.08, 0.15)
    report = {"rows": int(len(x)), "attack_row_share": float(attack.mean()), "alphas": alphas, "runs": {}, "attacker": {}, "twins": {}}
    full = [index[c] for g in GROUPS for c in GROUPS[g]]
    variants = [(f"tree {name}", "tree", [index[c] for g in groups for c in GROUPS[g]], False) for name, groups in SETS.items()]
    variants += [("tree + monotone priors (rejected)", "tree", full, True), ("capped tree", "capped", full, False), ("saturating ledger", "ledger", full, False)]
    holds = [None, "heartbeat_spam", "prolonged_waiting", "forged_client"]
    print("Each row: the alpha, among those tried, with the most legitimate time credited that keeps the attack credit at or under 5%")
    print("(the held-out family's own credit when one is held out).")
    print(f"{'estimator':34} {'held-out family':16} {'alpha':>5} {'prec':>6} {'legit':>6} {'unatt':>6} {'attack':>7} {'family':>7} {'worst legit':>11} {'worst atk':>9}")
    built = {}
    for name, kind, cols, monotone in variants:
        for out in holds:
            gone = family == (LEGIT + ATTACK).index(out) if out else np.zeros(len(x), bool)
            credit = make_estimator(kind, x, truth, builder, fit0 & ~gone, cal0 & ~gone, cols, alphas, monotone)
            built[(name, out)] = credit
            credits = credit(x)
            rows = {a: metrics(c, truth, family, attack, test, builder, task) for a, c in credits.items()}
            report["runs"][f"{name} | {out or 'none'}"] = {str(a): r for a, r in rows.items()}
            over = lambda r: r["families"][out] if out else r["attack_unsupported_share"]
            ok = [a for a in alphas if over(rows[a]) <= 0.05]
            pick = max(ok, key=lambda a: rows[a]["legit_recall"]) if ok else alphas[0]
            m = rows[pick]
            note = "" if ok else " *"
            print(f"{name:34} {out or '(all seen)':16} {pick:5} {m['precision_of_credited']*100:5.1f}% {m['legit_recall']*100:5.1f}% {m['unattended_recall']*100:5.1f}% {m['attack_unsupported_share']*100:6.1f}% "
                  f"{(over(m) if out else float('nan'))*100:6.1f}% {m['worst_legit_family_recall']*100:10.1f}% {m['worst_attack_family_credit']*100:8.1f}%{note}")
    print("* the 5% attack target was not reached at any alpha tried; the strictest alpha is shown")

    # Policy-aware attacker at a fixed alpha, against the finished policy, with a fixed probe budget.
    alpha, budgets = 0.02, (0, 25, 100, 300)
    legit_pool = x[fit0 & ~attack]
    print(f"\nPolicy-aware attacker at alpha {alpha}: credit per attack segment (truth is about 0.03) after a budget of probes each")
    print(f"{'estimator':34} {'held-out':16} " + " ".join(f"{b:>7}" for b in budgets))
    atk = np.flatnonzero(test & attack)
    atk = atk[np.random.default_rng(3).permutation(len(atk))[:600]]
    for name in ("tree + independent witness", "capped tree", "saturating ledger"):
        for out in (None, "heartbeat_spam"):
            credit = built[("tree + independent witness" if name.startswith("tree") else name, out)]
            fn = lambda rows, credit=credit: credit(rows, alpha)
            row = []
            for budget in budgets:
                got = adaptive_attacker(fn, x, atk, legit_pool, budget, np.random.default_rng(5))
                row.append(float(got.mean()))
            report["attacker"][f"{name} | {out or 'none'}"] = dict(zip(map(str, budgets), row))
            print(f"{name:34} {out or '(all seen)':16} " + " ".join(f"{v:7.3f}" for v in row))

    # What the attacker cannot forge is the provider witness. A ceiling on credit that rests on client evidence alone is the
    # one defence against a compromised client that the evidence hierarchy implies. It costs legitimate recall for every
    # builder whose work nothing outside the client corroborates, and this measures how much.
    witness = NAMES.index("provider_check_verified")
    print("\nCeiling on credit resting on client-reported evidence alone (a verified provider check lifts it), alpha 0.02:")
    print(f"{'policy':34} {'ceiling':>7} {'legit':>6} {'legit, no CI':>12} {'unatt':>6} {'attack':>7} {'attacker, 300 probes':>20}")
    for name in ("tree + independent witness", "saturating ledger"):
        credit = built[(name, None)]
        for ceiling in (1.0, 0.5, 0.3, 0.15):
            def gated(rows, ceiling=ceiling, credit=credit):
                c = credit(rows, 0.02)
                return np.where(rows[:, witness] == 1, c, np.minimum(c, ceiling))
            c = gated(x)
            m = metrics(c, truth, family, attack, test)
            quiet = test & ~attack & ~has_ci
            recall_no_ci = float(np.minimum(c[quiet], truth[quiet]).sum() / truth[quiet].sum())
            got = adaptive_attacker(gated, x, atk, legit_pool, 300, np.random.default_rng(5))
            report["runs"][f"{name} | ceiling {ceiling}"] = {"legit_recall": m["legit_recall"], "legit_recall_no_ci": recall_no_ci,
                                                              "unattended_recall": m["unattended_recall"], "attack": m["attack_unsupported_share"], "attacker_300": float(got.mean())}
            print(f"{name:34} {ceiling:7} {m['legit_recall']*100:5.1f}% {recall_no_ci*100:11.1f}% {m['unattended_recall']*100:5.1f}% {m['attack_unsupported_share']*100:6.1f}% {got.mean():20.3f}")

    # Observationally identical twins: the same rows of unattended agent work, once genuine and once fabricated.
    # Nothing a policy can do separates them, so credit c on the pair means recall c / truth and over-credit c - 0.03.
    print("\nIdentical twins (every observation the same; genuine unattended agent work against its fabricated copy):")
    mask = test & (family == LEGIT.index("unattended_agent"))
    mean_truth = truth[mask].mean()
    print(f"{'estimator':34} {'alpha':>5} {'genuine recall':>14} {'fabricated copy credit':>22}")
    for name in ("tree + independent witness", "capped tree", "saturating ledger"):
        credit = built[(name, None)]
        for alpha in (0.01, 0.02, 0.04):
            c = credit(x[mask], alpha)
            recall, copy = c.mean() / mean_truth, max(c.mean() - 0.03, 0)
            report["twins"][f"{name} | {alpha}"] = {"genuine_recall": float(recall), "fabricated_over_credit": float(copy)}
            print(f"{name:34} {alpha:5} {recall*100:13.1f}% {copy:21.3f}")
    print(f"For identical rows: credit of at most 0.08 keeps the copy under 5%, so genuine recall is at most {0.08 / mean_truth * 100:.0f}% (mean truth {mean_truth:.2f}).")
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=1)


if __name__ == "__main__":
    main()
