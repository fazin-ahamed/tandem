// SPDX-License-Identifier: AGPL-3.0-only
use ply::calibration::*;
use ply::model::{CreditDecision, EvidenceState, Flag, Metric, Origin, SignalFamily, Window};

const YES: SyntheticLabel = SyntheticLabel::Engaged(None);
const NO: SyntheticLabel = SyntheticLabel::NotEngaged;

// Both classes perform the same amount of activity. Only the human/agent share
// separates them; timestamps, source claims and split IDs do not reveal the label.
fn row(pool: &str, index: usize, human: bool, label: SyntheticLabel, stratum: Stratum) -> SyntheticRow {
    let metric = if human { Metric::TypedChars } else { Metric::AgentChars };
    SyntheticRow {
        participant: format!("{pool}/p{index}"), session: format!("{pool}/s{index}"), stratum, label,
        window: Window::new(0, 60, "example/project", Origin::Unknown)
            .with_count(metric, 1).with_count(Metric::KeyboardEvents, 1),
    }
}

fn pair(pool: &str) -> [SyntheticRow; 2] {
    [row(pool, 0, true, YES, Stratum::Standard), row(pool, 1, false, NO, Stratum::Standard)]
}

#[test]
fn bounded_aggregate_features_have_known_units_and_directions() {
    use Feature::*;
    use Metric as M;
    let same_error = Window::new(0, 60, "p", Origin::Unknown)
        .with_count(M::TestRuns, 5).with_count(M::TestFailures, 3).with_count(M::TestPasses, 2)
        .with_count(M::FailEditRunCycles, 2).with_count(M::ErrorMutations, 1)
        .with_count(M::DiffAdded, 6).with_count(M::DiffRemoved, 2).with_count(M::DeletedChars, 0)
        .with_count(M::TypedChars, 8).with_count(M::AgentChars, 2).with_count(M::KeyboardEvents, 2)
        .with_count(M::DiffHunks, 2).with_count(M::ViewportEvents, 1).with_count(M::SaveEvents, 1)
        .with_count(M::UndoEvents, 1).with_count(M::Reverts, 2).with_count(M::LinesSurviving, 3)
        .with_family(SignalFamily::Process).with_flag(Flag::HarnessAlive, true);
    let f = extract_features(&same_error).unwrap();
    for (feature, expected) in [(ErrorQuotient, 571), (Watwin, 714), (RepeatedErrorDensity, 250),
        (FailEditRun, 400), (ErrorMutation, 333), (TimeToGreen, 125), (Churn, 500),
        (UndoRevertDensity, 500), (HumanEditShare, 750), (InputPerCharacter, 250), (ViewportPerEdit, 500),
        (ProcessPresence, 1000), (HarnessPresence, 1000), (Burstiness, 0)] {
        assert_eq!(f.get(feature), expected, "{feature:?}");
    }
    assert_eq!(f.survival_trust_milli, 500);
    let changed = extract_features(&same_error.clone().with_count(M::ErrorMutations, 2)).unwrap();
    assert!(changed.get(RepeatedErrorDensity) < f.get(RepeatedErrorDensity));
    assert!(changed.get(ErrorQuotient) < f.get(ErrorQuotient));
    let green = extract_features(&same_error.clone().with_count(M::TestFailures, 0)
        .with_count(M::TestPasses, 5).with_count(M::FailEditRunCycles, 0)).unwrap();
    assert!(green.get(TimeToGreen) < f.get(TimeToGreen));
    assert_eq!(green.get(Watwin), 0);

    let mut shifted = same_error.with_count(M::CpuMicros, 999_999).with_count(M::AgentRuntimeSeconds, 40);
    shifted.start = 100;
    shifted.end = 101;
    shifted.origin_spans.clear();
    assert_eq!(f, extract_features(&shifted).unwrap(), "absolute time and raw durations are not features");
}

#[test]
fn empty_features_are_finite_and_channel_diversity_is_normalized() {
    let empty = Window::new(0, 60, "p", Origin::Unknown);
    let f = extract_features(&empty).unwrap();
    assert!(!f.has_activity);
    assert!(Feature::ALL.into_iter().all(|feature| f.get(feature) == 0));
    let single = empty.with_count(Metric::KeyboardEvents, 10);
    let balanced = single.clone().with_count(Metric::TypedChars, 10)
        .with_count(Metric::ViewportEvents, 10).with_count(Metric::TestRuns, 10);
    let one = extract_features(&single).unwrap();
    let four = extract_features(&balanced).unwrap();
    assert_eq!((one.get(Feature::Entropy), four.get(Feature::Entropy)), (0, 1000));
}

#[test]
fn temporal_features_use_only_contiguous_past_windows_in_the_same_session() {
    let failed = |start, hash: &str| {
        let mut w = Window::new(start, start + 60, "project", Origin::Unknown)
            .with_count(Metric::TestRuns, 1).with_count(Metric::TestFailures, 1);
        w.error_hash = Some(hash.repeat(32));
        w
    };
    let a = failed(0, "ab");
    let b = failed(60, "ab");
    let c = failed(120, "cd").with_count(Metric::ViewportEvents, 2);
    let green = Window::new(180, 240, "project", Origin::Unknown)
        .with_count(Metric::TestRuns, 1).with_count(Metric::TestPasses, 1);
    let mut h = FeatureHistory::default();
    let first = h.observe("s", &a).unwrap();
    let repeated = h.observe("s", &b).unwrap();
    let changed = h.observe("s", &c).unwrap();
    let fixed = h.observe("s", &green).unwrap();
    assert_eq!((first.get(Feature::RepeatedErrorDensity), repeated.get(Feature::RepeatedErrorDensity)), (0, 1000));
    assert_eq!((changed.get(Feature::RepeatedErrorDensity), changed.get(Feature::ErrorMutation)), (0, 1000));
    assert_eq!((repeated.get(Feature::Burstiness), changed.get(Feature::Burstiness)), (0, 500));
    assert_eq!((changed.get(Feature::TimeToGreen), fixed.get(Feature::TimeToGreen)), (1000, 500));
    let mut fresh = FeatureHistory::default();
    fresh.observe("other session", &c).unwrap();
    assert_eq!(fresh.observe("s", &green).unwrap(), extract_features(&green).unwrap());
    let mut gap = FeatureHistory::default();
    gap.observe("s", &b).unwrap();
    assert_eq!(gap.observe("s", &green).unwrap(), extract_features(&green).unwrap());
}

#[test]
fn seeded_sampling_keeps_whole_participants_and_replays_after_reordering() {
    let mut rows = Vec::new();
    for i in 0..256 {
        let a = row("sample", i, true, YES, Stratum::Standard);
        let mut b = row("sample", i + 256, false, NO, Stratum::Standard);
        b.participant.clone_from(&a.participant);
        rows.extend([a, b]);
    }
    let run = |rows: &[SyntheticRow]| {
        let split = SyntheticSplit::sampled(rows, 27).unwrap();
        let fitted = split.fit(51).unwrap();
        fitted.evaluate().unwrap()
    };
    let report = run(&rows);
    assert_eq!(report.sampling_seed, Some(27));
    let n = [report.training_labels, report.calibration[&Stratum::Standard].labeled,
        report.evaluation_windows, report.review_pool_windows];
    assert!(n.iter().all(|size| *size > 0 && *size % 2 == 0));
    assert_eq!(n.iter().sum::<usize>(), rows.len());
    rows.reverse();
    assert_eq!(run(&rows), report);
}

#[test]
fn split_ownership_is_checked_even_for_unlabeled_and_review_windows() {
    let train = pair("train");
    let mut other = pair("other");
    other[0].label = SyntheticLabel::Unseen;
    other[0].session.clone_from(&train[0].session);
    assert!(matches!(SyntheticSplit::new(&train, &other, &[], &[]), Err(CalibrationError::Overlap(_))));
    let mut other = pair("other");
    other[1].participant.clone_from(&train[1].participant);
    assert!(matches!(SyntheticSplit::new(&train, &[], &[], &other), Err(CalibrationError::Overlap(_))));
    let duplicate = [train[0].clone(), train[0].clone()];
    assert!(matches!(SyntheticSplit::new(&duplicate, &[], &[], &[]), Err(CalibrationError::Duplicate(_))));
    let split = SyntheticSplit::new(&[], &train, &[], &[]).unwrap();
    assert!(matches!(split.fit(7), Err(CalibrationError::EmptyTraining)));
}

#[test]
fn fitting_learns_separable_holdout_beyond_the_exact_prevalence_control() {
    let train = pair("train");
    let eval = pair("test");
    let cal: Vec<_> = (0..99).map(|i| row("cal", i, true, YES, Stratum::Standard)).collect();
    let split = SyntheticSplit::new(&train, &cal, &eval, &[]).unwrap();
    let fitted = split.fit(27).unwrap();
    let model = fitted.model();
    assert_eq!(model.bias_milli(), 500);
    assert!(model.stumps().len() > 1 && model.stumps().len() <= MAX_STUMPS);
    assert!(serde_json::to_vec(model).unwrap().len() < 1_000_000);
    let score = |r: &SyntheticRow| model.score_milli(&extract_features(&r.window).unwrap());
    assert!(score(&eval[0]) > 950);
    assert!(score(&eval[1]) < 50);
    let bytes = serde_json::to_vec(model).unwrap();
    assert!(bytes.len() <= MAX_MODEL_BYTES);
    assert_eq!(&BoostedStumps::from_json(&bytes).unwrap(), model);
    assert!(BoostedStumps::from_json(&vec![b' '; MAX_MODEL_BYTES + 1]).is_err());
    let report = fitted.evaluate().unwrap();
    assert_eq!(report.evidence_class, "synthetic");
    assert_eq!(report.calibrated, Counts { labeled: 2, engaged: 1, selected: 1, false_selected: 0 });
    assert_eq!(report.calibrated, report.uncalibrated);
    assert_eq!(report.prevalence_control, Counts { labeled: 2, engaged: 1, selected: 2, false_selected: 1 });
    assert_eq!(report.calibrated.coverage_milli(), Some(1000));
    assert_eq!(report.calibrated.selection_rate_milli(), Some(500));
    assert_eq!(report.calibrated.conditional_risk_milli(), Some(0));
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["calibrated"]["selection_rate_milli"], 500);
    assert_eq!(json["calibrated"]["conditional_coverage_milli"], 1000);
    assert_eq!(json["accessibility"]["LowSpec"]["empty_selection"], true);
    assert!(json["accessibility"]["LowSpec"]["conditional_risk_milli"].is_null());
    let zeroed = report.ablations.iter().find(|a| a.feature == Feature::HumanEditShare).unwrap();
    assert_eq!(zeroed.counts, report.prevalence_control);

    let mut reversed = train.clone();
    reversed.reverse();
    let replay = SyntheticSplit::new(&reversed, &cal, &eval, &[]).unwrap();
    let same = replay.fit(27).unwrap();
    assert_eq!(same.model().version_hash(), model.version_hash());
    assert_eq!(serde_json::to_vec(&same.evaluate().unwrap()).unwrap(), serde_json::to_vec(&report).unwrap());
    let mut flipped = train.clone();
    flipped[0].label = NO;
    flipped[1].label = YES;
    let changed = SyntheticSplit::new(&flipped, &cal, &eval, &[]).unwrap();
    assert_ne!(changed.fit(27).unwrap().model().version_hash(), model.version_hash());
}

#[test]
fn exact_one_sided_limits_round_outwards_at_the_acceptance_boundaries() {
    let bound = |k, n| clopper_pearson_upper_milli(k, n).unwrap();
    assert_eq!(bound(0, 0), None);
    assert!(clopper_pearson_upper_milli(2, 1).is_err());
    assert_eq!(bound(5, 5), Some(1000));
    // Beta(2,1) has inverse CDF sqrt(p); this is the .95, not .975, quantile.
    assert_eq!(bound(1, 2), Some(975));
    assert_eq!(bound(0, 98), Some(31));
    assert_eq!(bound(0, 99), Some(30));
    assert_eq!(bound(1, 156), Some(31));
    assert_eq!(bound(1, 157), Some(30));
}

#[test]
fn only_selected_known_labels_count_toward_each_stratums_risk_bound() {
    let train = pair("train");
    let mut cal = Vec::new();
    for (stratum, n, false_count) in [(Stratum::Standard, 99, 0), (Stratum::Voice, 99, 1),
        (Stratum::LowSpec, 98, 0)] {
        for i in 0..n {
            cal.push(row("cal", cal.len(), true, if i < false_count { NO } else { YES }, stratum));
        }
    }
    // Many true negatives in the voice cell must not dilute its one false selection.
    for _ in 0..160 { cal.push(row("cal", cal.len(), false, NO, Stratum::Voice)); }
    cal.push(row("cal", cal.len(), true, SyntheticLabel::Unseen, Stratum::LowSpec));
    cal.push(row("cal", cal.len(), false, NO, Stratum::OneHanded));
    let eval = pair("test");
    let split = SyntheticSplit::new(&train, &cal, &eval, &[]).unwrap();
    let fitted = split.fit(9).unwrap();
    let cells = fitted.cells();
    assert_eq!(cells[&Stratum::Voice].labeled, 259);
    assert_eq!(cells[&Stratum::Voice].selected, 99);
    assert_eq!(cells[&Stratum::Voice].false_selected, 1);
    assert_eq!(cells[&Stratum::LowSpec].labeled, 98);
    assert_eq!(cells[&Stratum::OneHanded].upper_milli, None);
    assert!(cells[&Stratum::Standard].passes());
    assert_eq!(cells.values().filter(|c| c.passes()).count(), 1);
    for (stratum, reason) in [(Stratum::Standard, Selection::Selected), (Stratum::Voice, Selection::RiskTooHigh),
        (Stratum::LowSpec, Selection::Undersupported), (Stratum::OneHanded, Selection::EmptyCell),
        (Stratum::Switch, Selection::EmptyCell)] {
        let d = fitted.selective_credit(&eval[0].window, stratum, &eval[0].session, None, None).unwrap();
        assert_eq!(d.selection, reason);
        assert_eq!(d.unseen, reason != Selection::Selected);
        assert_eq!(d.credited_seconds, if d.unseen { 0 } else { 60 });
    }
    assert_eq!(fitted.evaluate().unwrap().empty_calibration_cells, Stratum::ALL.len() - 3);
}

fn verified(start: i64) -> CreditDecision {
    CreditDecision { start, end: start + 60, state: EvidenceState::Solid, origin: Origin::Human,
        tracked_seconds: 60, engaged_seconds: 60, verified_seconds: 60, present_milli: 1000,
        rules: vec![], failed_invariants: vec![], unseen_reason: None, families: Default::default(),
        model_version: "synthetic-fixture".to_owned() }
}

#[test]
fn unseen_bridge_requires_two_adjacent_full_verified_neighbors_and_stays_unseen() {
    let train = pair("train");
    let split = SyntheticSplit::new(&train, &[], &[], &[]).unwrap();
    let fitted = split.fit(1).unwrap();
    let w = Window::new(60, 119, "p", Origin::Unknown);
    let left = verified(0);
    let right = verified(119);
    let l = Neighbor { receipt: &left, session: "s", project: "p" };
    let r = Neighbor { receipt: &right, session: "s", project: "p" };
    let credit = |a, b| fitted.selective_credit(&w, Stratum::Standard, "s", a, b).unwrap();
    let bridge = credit(Some(l), Some(r));
    assert!(bridge.unseen);
    assert_eq!(bridge.credit_milli, 500);
    assert_eq!(bridge.credited_seconds, 29); // floor, never round up to new time
    let partial = CreditDecision { verified_seconds: 59, ..left.clone() };
    let distant = verified(120);
    for (a, b) in [(None, Some(r)), (Some(l), None), (Some(l), Some(Neighbor { session: "else", ..r })),
        (Some(l), Some(Neighbor { project: "else", ..r })), (Some(Neighbor { receipt: &partial, ..l }), Some(r)),
        (Some(l), Some(Neighbor { receipt: &distant, ..r }))] {
        let d = credit(a, b);
        assert_eq!((d.unseen, d.credit_milli, d.credited_seconds), (true, 0, 0));
    }
}

#[test]
fn review_ranks_uncertainty_not_labels_and_never_enters_evaluation() {
    let mut train = pair("train").to_vec();
    train.push(row("train", 2, true, NO, Stratum::Standard)); // identical features, disputed outcome
    train.push(row("train", 3, false, NO, Stratum::Standard));
    let mut eval = pair("test").to_vec();
    eval.push(row("test", 2, true, SyntheticLabel::Unseen, Stratum::Standard));
    let review: Vec<_> = (0..6).map(|i| row("review", i, i % 2 == 1, SyntheticLabel::Unseen, Stratum::Standard)).collect();
    let split = SyntheticSplit::new(&train, &[], &eval, &review).unwrap();
    let fitted = split.fit(3).unwrap();
    let all = fitted.active_learning_queue(10).unwrap();
    assert_eq!(all.len(), 6);
    assert!(all[2].uncertainty_milli > all[3].uncertainty_milli);
    assert!(all.windows(2).all(|w| w[0].uncertainty_milli >= w[1].uncertainty_milli));
    assert_eq!(fitted.active_learning_queue(2).unwrap().as_slice(), &all[..2]);
    assert!(all.iter().all(|r| r.session.starts_with("review/")));
    let mut reverse = review.clone();
    reverse.reverse();
    let replay = SyntheticSplit::new(&train, &[], &eval, &reverse).unwrap();
    let again = replay.fit(3).unwrap();
    assert_eq!(all, again.active_learning_queue(10).unwrap());
    let report = fitted.evaluate().unwrap();
    assert_eq!((report.evaluation_windows, report.unseen_labels, report.calibrated.labeled), (3, 1, 2));
    assert_eq!(report.calibrated.conditional_risk_milli(), None);
    assert_eq!(report, again.evaluate().unwrap());
}

#[test]
fn matched_accessibility_inputs_recover_without_a_keystroke_or_survival_requirement() {
    let train = pair("train");
    let mut cal = Vec::new();
    let mut eval = Vec::new();
    for stratum in Stratum::ALL {
        let mut honest = row("test", eval.len(), true, YES, stratum);
        match stratum {
            Stratum::Voice => {
                honest.window.counts.clear();
                honest.window = honest.window.with_count(Metric::VoiceChars, 1).with_flag(Flag::VoiceInput, true);
            }
            Stratum::Switch | Stratum::OtherAccessibility => {
                honest.window.counts.remove(&Metric::KeyboardEvents);
                honest.window = honest.window.with_count(if stratum == Stratum::Switch { Metric::SwitchEvents }
                    else { Metric::EyeTrackingEvents }, 1).with_flag(Flag::AccessibilityMode, true);
            }
            Stratum::LowSpec => { honest.window.flags.insert(Flag::LowSpec, true); }
            Stratum::OneHanded => { honest.window.flags.insert(Flag::OneHanded, true); }
            Stratum::NonNativeKeyboard => { honest.window.counts.insert(Metric::ModifierEvents, 2); }
            Stratum::SlowTyping => { honest.window.counts.remove(&Metric::KeyboardEvents); }
            Stratum::Standard => {}
        }
        for _ in 0..MIN_SELECTED {
            let mut example = row("cal", cal.len(), true, YES, stratum);
            example.window = honest.window.clone();
            cal.push(example);
        }
        eval.push(honest);
        eval.push(row("test", eval.len(), false, NO, stratum));
    }
    let split = SyntheticSplit::new(&train, &cal, &eval, &[]).unwrap();
    let fitted = split.fit(5).unwrap();
    let report = fitted.evaluate().unwrap();
    for group in Stratum::ALL {
        assert_eq!(report.accessibility[&group], Counts { labeled: 2, engaged: 1, selected: 1, false_selected: 0 }, "{group:?}");
    }
    let edited = eval[0].window.clone().with_count(Metric::DiffAdded, 6);
    let f = extract_features(&edited).unwrap();
    let survived = extract_features(&edited.with_count(Metric::LinesSurviving, 6)).unwrap();
    assert_eq!((f.survival_trust_milli, survived.survival_trust_milli), (0, 1000));
    assert_eq!(fitted.model().score_milli(&f), fitted.model().score_milli(&survived));
    let passive = Window::new(0, 60, "p", Origin::Unknown).with_count(Metric::LinesSurviving, 5000);
    let d = fitted.selective_credit(&passive, Stratum::Standard, "test", None, None).unwrap();
    assert_eq!((d.selection, d.credited_seconds, d.unseen), (Selection::NoActivity, 0, true));
}

#[test]
fn struggle_annotations_cannot_multiply_time_and_t2_origin_is_not_a_label() {
    let train = pair("train");
    let cal: Vec<_> = (0..99).map(|i| row("cal", i, true, YES, Stratum::Standard)).collect();
    let mut eval: Vec<_> = [Struggle::S1, Struggle::S2, Struggle::S3, Struggle::S4, Struggle::S5]
        .into_iter().enumerate().map(|(i, s)| row("test", i, true, SyntheticLabel::Engaged(Some(s)), Stratum::Standard)).collect();
    let t2 = t2_agent_relabel(600).unwrap();
    let original = t2_agent_window(600).unwrap();
    assert_eq!((original.origin, t2.window.origin), (Origin::Agent, Origin::Human));
    assert_eq!(t2.label, NO);
    assert_eq!(extract_features(&original).unwrap(), extract_features(&t2.window).unwrap());
    eval.push(t2);
    let split = SyntheticSplit::new(&train, &cal, &eval, &[]).unwrap();
    let fitted = split.fit(12).unwrap();
    assert_eq!(fitted.evaluate().unwrap().calibrated, Counts { labeled: 6, engaged: 5, selected: 5, false_selected: 0 });
    let seconds: u64 = eval.iter().map(|r| fitted.selective_credit(&r.window, r.stratum, &r.session, None, None)
        .unwrap().credited_seconds).sum();
    assert_eq!(seconds, 5 * 60);
}
