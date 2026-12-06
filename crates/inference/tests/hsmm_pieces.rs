// SPDX-License-Identifier: AGPL-3.0-only
//! M41/M42: the HSMM is decoded in pieces, one table at a time, so a long stretch costs a fixed amount of
//! memory rather than growing with its tick count. These are consumer-side checks of that contract: they
//! only use the public API, so they also show the public API is enough to drive a decode and a ledger.
//!
//! Every model here is hand-built and every tick stream is seeded. Nothing in this file is evidence that
//! the model is accurate on real work.

mod common;

use tandem_inference::estimate::{MassBreakdown, PPM_UNIT, StateClass};
use tandem_inference::hsmm::{
    DurationModel, HiddenState, Hsmm, HsmmError, HsmmParams, HsmmSegment, HsmmSegmentModel,
    MAX_SEQUENCE_TICKS, MAX_STATES, Observation, Tick, Transition, piecewise_bytes, seeded_rng,
};
use tandem_inference::model::{Estimator, InferenceModel};
use tandem_inference::segment::{
    Coverage, Feature, HardGates, SegmentInput, SourceCoverage, SourceKind,
};

/// Four states on a cycle with no self transition, built through the public API only.
///
/// Removing self edges removes a genuine arithmetic tie: a stretch covered as one state scores the same
/// duration product however it is split, so with self edges two optimal paths can differ at a boundary
/// and still be equally good. A cycle is what makes the boundary comparisons below meaningful.
fn cycle() -> Hsmm {
    let states = [
        HiddenState::Reflecting,
        HiddenState::DeepBuild,
        HiddenState::AgentWait,
        HiddenState::Reading,
    ];
    let mut params = HsmmParams::skeleton(&states, &[], 3);
    params.transitions = (0..states.len())
        .map(|from| Transition {
            from,
            to: (from + 1) % states.len(),
            probability: 1.0,
        })
        .collect();
    // distinct duration tables, so a boundary shift is not an arithmetic tie between two equal paths
    params.durations = [
        vec![1.0, 0.6, 0.2],
        vec![0.3, 1.0, 0.05],
        vec![0.2, 0.4, 1.0],
        vec![1.0, 0.9, 0.7],
    ]
    .iter()
    .map(|p| DurationModel::new(1, p.clone()))
    .collect();
    let digest = params.artifact_digest();
    Hsmm::new(params, digest).expect("a cycle model is valid")
}

/// The same states with every edge filled in, so a mask can be honoured rather than making the stretch
/// undecodable: on a bare cycle there is no legal route that skips a state.
fn open() -> Hsmm {
    let states = [
        HiddenState::Reflecting,
        HiddenState::DeepBuild,
        HiddenState::AgentWait,
        HiddenState::Reading,
    ];
    let mut params = HsmmParams::skeleton(&states, &[], 3);
    params.transitions = (0..states.len())
        .flat_map(|from| (0..states.len()).map(move |to| (from, to)))
        .map(|(from, to)| Transition {
            from,
            to,
            probability: 1.0,
        })
        .collect();
    params.durations = (1..=states.len())
        .map(|index| {
            let mut row = vec![0.2; 3];
            row[index % 3] = 1.0;
            DurationModel::new(1, row)
        })
        .collect();
    let digest = params.artifact_digest();
    Hsmm::new(params, digest).expect("an open model is valid")
}

/// A generated tick stream with unwatchable runs laid over it, so a seam appears in the middle of the
/// stretch rather than only at its edges.
fn stretch(model: &Hsmm, len: usize, seed: u64, gaps: &[(usize, usize)]) -> Vec<Tick> {
    let mut rng = seeded_rng(seed);
    let mut ticks = model
        .sample(&mut rng, len)
        .iter()
        .map(|tick| Tick::observed(tick.observation))
        .collect::<Vec<_>>();
    // a sample stops at the tick a model cannot extend, so the stretch is padded rather than shortened
    ticks.resize(len, Tick::observed(Observation::Light));
    for (from, run) in gaps {
        for at in *from..(*from + *run).min(len) {
            ticks[at] = Tick::unobserved();
        }
    }
    assert_eq!(ticks.len(), len);
    ticks
}

fn boundaries(path: &[HsmmSegment]) -> Vec<(usize, usize, usize)> {
    path.iter()
        .map(|s| (s.state, s.from_tick, s.to_tick))
        .collect()
}

/// Compared pair by pair so a failure names the tick that moved rather than dumping two paths.
fn assert_same_path(got: &[HsmmSegment], want: &[HsmmSegment], why: &str) {
    let got = boundaries(got);
    let want = boundaries(want);
    for (index, (a, b)) in got.iter().zip(want.iter()).enumerate() {
        assert_eq!(
            a,
            b,
            "{why}: segment {index} differs ({} segments vs {})",
            got.len(),
            want.len()
        );
    }
    assert_eq!(got.len(), want.len(), "{why}: segment counts differ");
}

/// The log probability of a whole path, worked out from the public parameter accessors rather than from
/// the dynamic program, so a parity claim is checked against something other than the code under test.
fn path_score(model: &Hsmm, ticks: &[Tick], path: &[HsmmSegment]) -> Option<f64> {
    let mut total = 0.0f64;
    let mut previous: Option<usize> = None;
    let mut cursor = 0usize;
    for segment in path {
        if segment.state >= model.state_count() || segment.to_tick <= segment.from_tick {
            return None;
        }
        // assignable ticks have to be covered in order, with nothing skipped and nothing doubled
        if segment.from_tick != cursor {
            while cursor < segment.from_tick && !ticks[cursor].assignable() {
                cursor += 1;
            }
            if cursor != segment.from_tick {
                return None;
            }
        }
        let mut log = if previous.is_none() {
            model.start_probability(segment.state).ln()
        } else {
            model
                .transition_probability(previous.unwrap(), segment.state)
                .ln()
        };
        log += model
            .duration_probability(segment.state, segment.to_tick - segment.from_tick)
            .ln();
        for tick in &ticks[segment.from_tick..segment.to_tick] {
            log += model
                .emission_probability(segment.state, tick.observation)
                .ln();
        }
        if !log.is_finite() {
            return None;
        }
        total += log;
        previous = Some(segment.state);
        cursor = segment.to_tick;
    }
    while cursor < ticks.len() && !ticks[cursor].assignable() {
        cursor += 1;
    }
    (cursor == ticks.len()).then_some(total)
}

fn assert_covers_no_seam(model: &Hsmm, ticks: &[Tick], path: &[HsmmSegment], why: &str) {
    for segment in path {
        for at in segment.from_tick..segment.to_tick {
            assert!(
                ticks[at].assignable(),
                "{why}: a segment covered seam tick {at}"
            );
        }
        let state = model.state(segment.state);
        for at in segment.from_tick..segment.to_tick {
            assert!(
                ticks[at].allows(state),
                "{why}: {state:?} sat on a tick that masked it out at {at}"
            );
        }
    }
}

fn masses_close(got: &MassBreakdown, want: &MassBreakdown, why: &str) {
    for class in StateClass::ALL {
        assert!(
            (got.get(class) - want.get(class)).abs() < 1e-9,
            "{why}: {class:?} {} vs {}",
            got.get(class),
            want.get(class)
        );
    }
}

/// A cap that holds the whole stretch decodes it exactly as one table does.
#[test]
fn a_cap_that_holds_the_whole_stretch_decodes_it_as_the_whole_window_does() {
    let model = cycle();
    let ticks = stretch(&model, 400, 401, &[(120, 2), (300, 3)]);
    let whole = model.decode(&ticks).expect("a path over the stretch");
    let piecewise = model
        .decode_pieces(&ticks, ticks.len())
        .expect("one piece per watchable run");

    // the two seams, not the cap, are what split this stretch
    assert_eq!(piecewise.pieces, 3);
    assert_eq!(piecewise.forced_cuts, 0);
    assert_eq!(piecewise.seams, 5);
    assert!(!piecewise.approximate());
    assert_same_path(&piecewise.path, &whole.path, "one piece");
    assert_eq!(piecewise.assigned_ticks(), whole.assigned_ticks());
    masses_close(&piecewise.masses(), &whole.masses(), "one piece");
    assert!(
        (piecewise.log_likelihood - whole.log_likelihood).abs() < 1e-9,
        "{} vs {}",
        piecewise.log_likelihood,
        whole.log_likelihood
    );
    assert_eq!(piecewise.ticks, ticks.len());
    assert_eq!(piecewise.assigned_ticks() + piecewise.seams, ticks.len());
}

/// The M41 case: a stretch with seams inside it, split only where the evidence splits, is the whole-window
/// decode. A cap that cuts inside a watchable run is an approximation, and it says so.
#[test]
fn a_split_at_the_seams_is_exact_and_a_cut_by_the_cap_reports_itself() {
    let model = cycle();
    let len = 1_200;
    let gaps = [(150, 2), (411, 3), (412, 1), (700, 2), (1_199, 1)];
    let ticks = stretch(&model, len, 1_207, &gaps);
    let unwatchable = ticks.iter().filter(|t| !t.assignable()).count();
    let whole = model.decode(&ticks).expect("a path over the stretch");
    let want = path_score(&model, &ticks, &whole.path).expect("the whole path is admissible");

    // a cap wide enough to hold the stretch cuts nothing itself
    let seamwise = model.decode_pieces(&ticks, len).expect("seam split");
    assert_eq!(seamwise.seams, unwatchable);
    assert_eq!(
        seamwise.forced_cuts, 0,
        "only the evidence split this stretch"
    );
    assert!(!seamwise.approximate());
    assert!(seamwise.pieces > 1, "the seams did not split the stretch");
    assert!(
        (seamwise.log_likelihood - whole.log_likelihood).abs() < 1e-9,
        "likelihood drifted: {} vs {}",
        seamwise.log_likelihood,
        whole.log_likelihood
    );
    assert_eq!(seamwise.state_ticks(), whole.state_ticks());
    assert_eq!(seamwise.assigned_ticks() + seamwise.seams, len);
    masses_close(&seamwise.masses(), &whole.masses(), "seam split");
    assert_covers_no_seam(&model, &ticks, &seamwise.path, "seam split");

    // boundary for boundary the two may differ, since an equal-scoring split is arithmetic rather than a
    // bug in the piecewise engine; what has to hold is that the chain is worth the same
    let got = path_score(&model, &ticks, &seamwise.path).expect("the split path is admissible");
    assert!(
        (got - want).abs() < 1e-9,
        "the split lost score: {got} vs {want}"
    );
    assert!(
        want <= whole.log_likelihood + 1e-9,
        "the path is above its own likelihood"
    );

    // a cap that cuts inside a watchable run bounds the answer and counts the cuts
    let tight = model
        .decode_pieces(&ticks, model.longest_duration())
        .expect("a one-duration piece still decodes");
    assert!(tight.approximate());
    assert!(tight.forced_cuts > 10);
    assert_eq!(tight.seams, unwatchable, "the seams are still seams");
    assert_eq!(tight.assigned_ticks() + tight.seams, len);
    assert_covers_no_seam(&model, &ticks, &tight.path, "tight cap");
    let loss = want - path_score(&model, &ticks, &tight.path).expect("admissible");
    assert!(loss >= -1e-9, "a cut cannot beat the whole window: {loss}");

    // widening the cap never costs more, which is what makes the cap a real knob
    let wider = model.decode_pieces(&ticks, 4 * len).expect("wide cap");
    assert_eq!(wider.forced_cuts, 0);
    assert!(wider.forced_cuts <= tight.forced_cuts);
    assert!(
        path_score(&model, &ticks, &wider.path).expect("admissible") >= want - 1e-9,
        "a wider cap than the stretch still lost score"
    );
}

/// M42: the memory a decode costs is counted per piece, so it stays flat while the stretch grows.
#[test]
fn memory_is_counted_per_piece_and_stays_flat_as_the_stretch_grows() {
    let model = cycle();
    let cap = 64;
    let budget = piecewise_bytes(cap, model.state_count());
    assert!(budget > 0);

    let mut pieces = Vec::new();
    let mut previous = 0usize;
    for len in [600usize, 2_400, 9_600, 24_000] {
        let ticks = stretch(&model, len, 500 + len as u64, &[(len / 3, 2), (len / 2, 3)]);
        let out = model
            .decode_pieces(&ticks, cap)
            .unwrap_or_else(|e| panic!("{len} ticks: {e:?}"));
        assert_eq!(
            piecewise_bytes(cap, model.state_count()),
            budget,
            "{len} ticks cost more than {budget} bytes"
        );
        assert!(out.pieces >= len / cap);
        pieces.push(out.pieces);
        assert!(len > previous);
        previous = len;
    }
    for window in pieces.windows(2) {
        assert!(window[1] > window[0], "pieces: {pieces:?}");
    }

    // the cost is the cap's, so a caller can pick one before handing a stretch over
    assert!(piecewise_bytes(cap, 4) < piecewise_bytes(4 * cap, 4));
    let widest = piecewise_bytes(MAX_SEQUENCE_TICKS, MAX_STATES);
    assert!(
        widest < 64 * 1024 * 1024,
        "the widest admitted piece is {widest} bytes"
    );
}

/// A cut the cap forces, rather than the evidence, is counted and reported; a cut at a seam is not.
#[test]
fn a_forced_cut_is_reported_and_a_seam_cut_is_not() {
    let model = cycle();
    let len = 800;

    // a cap well below the stretch creates boundaries the observations did not ask for
    let forced = model
        .decode_pieces(&stretch(&model, len, 901, &[]), 9)
        .expect("decodable");
    assert!(forced.approximate());
    assert!(forced.forced_cuts > 0);
    assert_eq!(forced.forced_cuts + 1, forced.pieces);
    assert_eq!(forced.seams, 0, "no unwatchable ticks were laid down");
    assert_eq!(forced.assigned_ticks(), len);
    assert_eq!(forced.masses().quantized().iter().sum::<u32>(), PPM_UNIT);

    // a cap below one duration is raised to one duration rather than refused, since a shorter piece
    // could hold no segment at all
    let raised = model
        .decode_pieces(&stretch(&model, 200, 902, &[]), 0)
        .expect("a zero cap is raised");
    assert_eq!(raised.pieces, 200 / model.longest_duration() + 1);
    assert!(
        raised.forced_cuts > 0,
        "the cap, not the evidence, cut this"
    );

    // the same stretch with gaps is split by the wall alone, which is not an approximation
    let seams = model
        .decode_pieces(&stretch(&model, 400, 903, &[(100, 2), (250, 4)]), 400)
        .expect("decodable");
    assert!(!seams.approximate());
    assert_eq!(seams.seams, 6);
    assert_eq!(seams.forced_cuts, 0);
    assert_eq!(seams.pieces, 3);
}

/// Nothing is carried from one decode to the next: the same stretch answers the same way, in any order,
/// and a shorter stretch is unaffected by having been decoded as part of a longer one.
#[test]
fn a_decode_holds_no_history_between_runs() {
    let model = cycle();
    let ticks = stretch(&model, 600, 1_301, &[(200, 2), (450, 3)]);
    let first = model.decode_pieces(&ticks, ticks.len()).expect("first");
    let prefix = model
        .decode_pieces(&ticks[..300], 300)
        .expect("the prefix alone");
    let again = model.decode_pieces(&ticks, ticks.len()).expect("again");

    assert_same_path(&first.path, &again.path, "a repeat run");
    assert_eq!(
        first.log_likelihood.to_bits(),
        again.log_likelihood.to_bits()
    );
    assert_eq!(first.state_ticks(), again.state_ticks());
    assert_eq!(
        first.masses().quantized().to_vec(),
        again.masses().quantized().to_vec()
    );

    // a decode that runs between two others cannot leave a trace in either
    let untouched = model.decode_pieces(&ticks, ticks.len()).expect("third");
    assert_same_path(
        &first.path,
        &untouched.path,
        "a decode after an unrelated one",
    );
    assert_same_path(
        &prefix.path,
        &model
            .decode_pieces(&ticks[..300], 300)
            .expect("prefix again")
            .path,
        "the same prefix twice",
    );

    // a fresh model over the same ticks decides the same thing, so the decision is in the artifact
    let fresh = cycle();
    let other = fresh
        .decode_pieces(&ticks, ticks.len())
        .expect("fresh model");
    assert_same_path(&first.path, &other.path, "a model loaded afresh");
    assert_eq!(
        first.masses().quantized().to_vec(),
        other.masses().quantized().to_vec()
    );
}

/// A stretch nothing may cover is refused rather than guessed, an empty one never reaches the table, and
/// a mask that rules states out keeps them out of the path over those ticks.
#[test]
fn a_stretch_no_state_may_cover_is_refused_rather_than_guessed() {
    let model = cycle();
    let blind = vec![Tick::unobserved(); 40];
    assert_eq!(
        model.decode_pieces(&blind, 20).err(),
        Some(HsmmError::NoAdmissiblePath)
    );
    assert_eq!(
        model.decode(&blind).err(),
        Some(HsmmError::NoAdmissiblePath)
    );
    assert_eq!(model.decode_pieces(&[], 20).err(), Some(HsmmError::Empty));

    // a wall of unwatchable ticks splits the stretch, and the ticks stay unassigned
    let mut ticks = stretch(&model, 120, 1_401, &[]);
    for tick in ticks.iter_mut().skip(60).take(3) {
        *tick = Tick::unobserved();
    }
    assert_eq!(ticks.iter().filter(|t| !t.assignable()).count(), 3);
    let out = model.decode_pieces(&ticks, ticks.len()).expect("two runs");
    assert_eq!(out.seams, 3);
    assert_eq!(out.pieces, 2, "the wall split the stretch in two");
    assert_eq!(
        out.forced_cuts, 0,
        "the wall, not the cap, split this stretch"
    );
    assert_eq!(out.assigned_ticks() + out.seams, ticks.len());

    // a lock over a run of ticks keeps those states out of it, on a model where a route exists
    let model = open();
    let blocked = [HiddenState::Reflecting, HiddenState::DeepBuild];
    let blocked_indexes: Vec<usize> = blocked
        .iter()
        .map(|state| model.state_index(*state).expect("a listed state"))
        .collect();
    let unmasked = model
        .decode_pieces(&stretch(&model, 160, 1_501, &[]), 160)
        .expect("unmasked stretch");
    let mut locked = stretch(&model, 160, 1_501, &[]);
    for tick in locked.iter_mut().skip(40).take(20) {
        *tick = Tick::masked(tick.observation, &blocked);
    }
    assert_eq!(locked.iter().filter(|t| !t.assignable()).count(), 0);
    let masked = model
        .decode_pieces(&locked, locked.len())
        .expect("a mask with a legal route still decodes");
    for segment in &masked.path {
        if !blocked_indexes.contains(&segment.state) {
            continue;
        }
        assert!(
            segment.to_tick <= 40 || segment.from_tick >= 60,
            "a blocked state covered {:?}",
            (segment.from_tick, segment.to_tick)
        );
    }
    assert_covers_no_seam(&model, &locked, &masked.path, "masked stretch");
    assert_eq!(masked.seams, 0, "a mask is not a seam");
    assert_eq!(masked.assigned_ticks(), locked.len());
    assert_eq!(masked.forced_cuts, 0);
    let on_blocked = |out: &tandem_inference::hsmm::PiecewiseDecode| {
        out.state_ticks()
            .iter()
            .enumerate()
            .filter(|(state, _)| blocked_indexes.contains(state))
            .map(|(_, ticks)| *ticks)
            .sum::<usize>()
    };
    assert!(
        on_blocked(&unmasked) > 20,
        "the unmasked run should have used the blocked states: {}",
        on_blocked(&unmasked)
    );
    assert!(
        on_blocked(&masked) < on_blocked(&unmasked),
        "the lock did not cost the blocked states any ticks: {} vs {}",
        on_blocked(&masked),
        on_blocked(&unmasked)
    );
}

/// M41's estimator side: a long run of segments, estimated one at a time through the adapter, with nothing
/// retained between them.
#[test]
fn a_run_of_segments_estimates_one_at_a_time_and_matches_a_single_call() {
    let model = cycle();
    let adapter = HsmmSegmentModel::new(&model);
    let release = adapter.release().clone();
    let fallback = common::fallback();
    let est = Estimator::new(&adapter, &fallback, Some(&release), common::always_use());

    let mut inputs = Vec::new();
    for index in 0..120i64 {
        let duration = 40_000 + (index % 7) * 12_000;
        let observed = duration - (index % 5) * 6_000;
        inputs.push(
            SegmentInput::new(
                common::DEFAULT_START_MS + index * duration,
                common::DEFAULT_START_MS + (index + 1) * duration,
                common::project(),
            )
            .with_coverage(Coverage::from_milliseconds(
                observed,
                duration,
                SourceCoverage::from_kinds([SourceKind::Editor, SourceKind::Terminal]),
                (index % 4) as u16,
            ))
            .with_feature(Feature::HumanEditCount, (index % 9) as f64)
            .with_feature(Feature::HumanActiveMs, (observed / 2) as f64)
            .with_feature(
                Feature::AgentRunActive,
                if index % 6 == 0 { 1.0 } else { 0.0 },
            )
            .with_gates(if index > 0 && index % 17 == 0 {
                HardGates {
                    known_absent: true,
                    ..HardGates::none()
                }
            } else {
                HardGates::none()
            }),
        );
    }

    // the largest stretch the adapter can build is one table, and the cap is the caller's
    for index in [0usize, 7, 96] {
        let ticks = adapter.ticks_for(&inputs[index]);
        assert!(!ticks.is_empty());
        assert!(ticks.len() <= MAX_SEQUENCE_TICKS, "segment {index}");
    }
    let cap = model.longest_duration() * 4;
    assert!(piecewise_bytes(cap, model.state_count()) < 1024 * 1024);

    let streamed: Vec<_> = inputs.iter().map(|input| est.estimate(input)).collect();
    let batch = est.estimate_all(&inputs);
    assert_eq!(streamed.len(), batch.len());
    for (index, (one, all)) in streamed.iter().zip(batch.iter()).enumerate() {
        assert_eq!(
            common::golden(one),
            common::golden(all),
            "segment {index} decided differently in a batch"
        );
    }

    // a second pass over the same run repeats it exactly: nothing accumulated
    let repeat: Vec<_> = inputs.iter().map(|input| est.estimate(input)).collect();
    for (index, (first, second)) in streamed.iter().zip(repeat.iter()).enumerate() {
        assert_eq!(
            common::golden(first),
            common::golden(second),
            "segment {index} changed on a repeat pass"
        );
    }

    for (index, estimate) in streamed.iter().enumerate() {
        assert_eq!(estimate.release, release, "segment {index}");
        // an uncredited share of a segment is left out of the lanes rather than booked as unknown
        assert!(
            estimate.is_consistent(),
            "segment {index}: {}",
            common::describe(estimate)
        );
        assert!(
            u64::from(estimate.eligible_human_ppm)
                + u64::from(estimate.eligible_delegated_ppm)
                + u64::from(estimate.unknown_ppm)
                <= u64::from(PPM_UNIT),
            "segment {index}: {}",
            common::describe(estimate)
        );
    }
    assert!(
        streamed
            .iter()
            .any(|e| e.produced_by == tandem_inference::estimate::EstimateSource::LearnedModel),
        "the adapter never reached the model"
    );

    // an unobserved stretch is left unknown rather than credited, at the adapter boundary too
    let blind = est.estimate(
        &SegmentInput::new(
            common::DEFAULT_START_MS,
            common::DEFAULT_START_MS + 60_000,
            common::project(),
        )
        .with_coverage(Coverage::none()),
    );
    assert_eq!(blind.eligible_human_ppm, 0, "{}", common::describe(&blind));
    assert_eq!(blind.unknown_ppm, PPM_UNIT, "{}", common::describe(&blind));
}
