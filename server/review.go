// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"io"
	"math/big"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"
)

const maxClaimRanges = 600
const sampleBySeconds = 2
const originalAccess = "(s.reviewer=$1 AND s.grant_expires>now() AND s.revoked_at IS NULL)"
const appealAccess = "(s.appeal_reviewer=$1 AND s.appeal_grant_expires>now())"
const claimStatus = `CASE WHEN s.appeal_decided_at IS NOT NULL THEN 'Appeal decided'
	WHEN s.appeal_reviewer IS NOT NULL AND s.appeal_grant_expires>now() THEN 'Appeal shared'
	WHEN s.appeal_reason<>'' THEN 'Appeal awaiting sharing'
	WHEN s.decision_at IS NOT NULL THEN 'Decided' WHEN s.revoked_at IS NOT NULL THEN 'Access withdrawn'
	WHEN s.grant_expires<=now() THEN 'Access expired' WHEN s.grant_expires IS NOT NULL THEN 'Shared'
	ELSE 'Awaiting consent' END`

type rangeView struct {
	Position          int
	StartS            int64
	EndS              int64
	Human             bool
	Sample            string
	Approved          bool
	InitiallyApproved bool
	Evidence          *evidenceCounts
	Loops             []string
}

func (p rangeView) StartTime() string { return time.Unix(p.StartS, 0).UTC().Format("Jan 02, 15:04:05") }
func (p rangeView) EndTime() string   { return time.Unix(p.EndS, 0).UTC().Format("Jan 02, 15:04:05") }
func (p rangeView) Seconds() int64    { return p.EndS - p.StartS }
func (p rangeView) UnclassifiedSeconds() int64 {
	return p.Seconds() - p.Evidence.Seconds.Covered()
}

type claimView struct {
	ID, Project, Reviewer, Commit, Status, Decision, Appeal string
	Owner, CanDecide, HasEvidence                           bool
	Claimed, Approved                                       int64
	Grant                                                   *time.Time
	CommitChecked, CommitDate                               *time.Time
	CommitCheckMessage                                      string
	AIUse, BuilderNote                                      string
	EvidenceRevision                                        int64
	PreviewChanged                                          bool
	SamplePolicy                                            int
	FrozenAt                                                time.Time
	WindowStart, WindowEnd                                  int64
	SampleDraws                                             []int64
	DirectSeconds, RandomSeconds, LowerCoverageSeconds      int64
	RangeGroups                                             [2]rangeGroup
	InitialApproved                                         int64
	AppealReviewer, AppealDecision                          string
	AppealGrant                                             *time.Time
	AppealGrantRevision                                     int64
	CanWithdraw, CanShareAppeal, Appealed, ReviewingAppeal  bool
	Policy                                                  creditPolicy
	Runs                                                    []rangeView
	Loops                                                   []loopView
	StruggleSeconds                                         int64
	Breakdown                                               []segment
	Totals, FirstTotals                                     creditTotals
	Decided                                                 bool
}

func (c claimView) StartDate() string { return time.Unix(c.WindowStart, 0).UTC().Format(time.DateOnly) }
func (c claimView) EndDate() string   { return time.Unix(c.WindowEnd, 0).UTC().Format(time.DateOnly) }

type rangeGroup struct {
	Sampled bool
	Ranges  []rangeView
}

type claimIndex struct {
	Projects []project
	Own      []claimView
	Assigned []claimView
}

func (a *application) submissions(w http.ResponseWriter, r *http.Request) {
	owner, ok := a.requireAccount(w, r)
	if !ok {
		return
	}
	ctx := r.Context()
	rows, err := a.db.Query(ctx, `SELECT id::text,label,repository FROM projects WHERE member_id=$1 ORDER BY label`, owner.ID)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	projects, err := pgx.CollectRows(rows, pgx.RowToStructByPos[project])
	if err != nil {
		reviewUnavailable(w)
		return
	}
	rows, err = a.db.Query(ctx, `SELECT s.id::text,s.project_label,s.owner=$1,
		CASE WHEN s.owner<>$1 AND `+originalAccess+` THEN CASE WHEN s.decision_at IS NULL THEN 'Shared' ELSE 'Decided' END
		ELSE `+claimStatus+` END FROM submissions s
		WHERE s.owner=$1 OR `+originalAccess+` OR `+appealAccess+`
		ORDER BY s.frozen_at DESC LIMIT 100`, owner.ID)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	defer rows.Close()
	data := claimIndex{Projects: projects}
	for rows.Next() {
		var entry claimView
		if err := rows.Scan(&entry.ID, &entry.Project, &entry.Owner, &entry.Status); err != nil {
			reviewUnavailable(w)
			return
		}
		if entry.Owner {
			data.Own = append(data.Own, entry)
		} else {
			data.Assigned = append(data.Assigned, entry)
		}
	}
	if rows.Err() != nil {
		reviewUnavailable(w)
		return
	}
	render(w, "submissions", data)
}

func reviewUnavailable(w http.ResponseWriter) {
	http.Error(w, "Review unavailable", http.StatusServiceUnavailable)
}

func orderedWindows(ledger []span, project string) ([]rangeView, error) {
	var ranges []rangeView
	for _, interval := range ledger {
		if interval.Project != project {
			continue
		}
		for start := interval.StartS; start < interval.EndS; {
			end := min(start+300, interval.EndS)
			ranges = append(ranges, rangeView{Position: len(ranges) + 1, StartS: start, EndS: end, Human: interval.Human})
			if len(ranges) > maxClaimRanges {
				return nil, errClaimTooLarge
			}
			start = end
		}
	}
	return ranges, nil
}

func selectSamples(ranges []rangeView, randomness io.Reader) ([]int64, error) {
	draws := make([]int64, 0, 2)
	var remaining int64
	for _, part := range ranges {
		remaining += part.Seconds()
	}
	for i := 0; i < 2 && remaining > 0; i++ {
		draw, err := rand.Int(randomness, big.NewInt(remaining))
		if err != nil {
			return nil, err
		}
		second := draw.Int64()
		draws = append(draws, second)
		for index, part := range ranges {
			if part.Sample != "" {
				continue
			}
			if second < part.Seconds() {
				ranges[index].Sample = "random"
				remaining -= part.Seconds()
				break
			}
			second -= part.Seconds()
		}
	}
	for range 2 {
		candidate := -1
		for i, sample := range ranges {
			if !sample.Human && sample.Sample == "" && (candidate == -1 || sample.Seconds() > ranges[candidate].Seconds()) {
				candidate = i
			}
		}
		if candidate == -1 {
			break
		}
		ranges[candidate].Sample = "lower coverage"
	}
	return draws, nil
}

var (
	errClaimTooLarge = errors.New("claim exceeds interval limit")
	errEmptyClaim    = errors.New("no tracked time")
	errCommitLink    = errors.New("unrelated commit")
	errReviewScope   = errors.New("review unavailable for this account")
	errReviewInput   = errors.New("invalid review fields")
	errAwardConflict = errors.New("already awarded time")
)

func (a *application) freezeSubmission(w http.ResponseWriter, r *http.Request) {
	owner, ok := a.requireAccount(w, r)
	if !ok || !readForm(w, r) {
		return
	}
	projectID, reviewer := r.PostForm.Get("project"), r.PostForm.Get("reviewer")
	start, startErr := time.Parse(time.DateOnly, r.PostForm.Get("start"))
	end, endErr := time.Parse(time.DateOnly, r.PostForm.Get("end"))
	now := time.Now().Unix()
	if startErr != nil || endErr != nil || !end.After(start) || end.Sub(start) > 14*24*time.Hour ||
		start.Unix() < now-retentionDays*daySeconds || start.Unix() >= now || end.Unix() > utcDay(now)+daySeconds ||
		!uuidPattern.MatchString(projectID) || !handlePattern.MatchString(reviewer) || reviewer == owner.Handle {
		http.Error(w, "Choose a project, another approved reviewer, and up to 14 recent UTC days", http.StatusBadRequest)
		return
	}
	id, err := a.freeze(r.Context(), owner.ID, projectID, reviewer, strings.TrimSpace(r.PostForm.Get("commit")), start.Unix(), end.Unix(), now)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		http.Error(w, "Unknown project or reviewer", http.StatusNotFound)
	case errors.Is(err, errEmptyClaim):
		http.Error(w, "No synced time was found for that project and period", http.StatusUnprocessableEntity)
	case errors.Is(err, errClaimTooLarge):
		http.Error(w, "Choose a shorter period. This claim has too many recorded ranges", http.StatusBadRequest)
	case errors.Is(err, errCommitLink):
		http.Error(w, "Use an exact commit URL from the linked GitHub repository", http.StatusBadRequest)
	case err != nil:
		reviewUnavailable(w)
	default:
		http.Redirect(w, r, "/submissions/"+id, http.StatusSeeOther)
	}
}

func (a *application) freeze(ctx context.Context, owner int64, projectID, reviewerHandle, commit string, start, end, now int64) (string, error) {
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return "", err
	}
	defer tx.Rollback(ctx)
	var locked int64
	if err := tx.QueryRow(ctx, `SELECT id FROM members WHERE id=$1 FOR UPDATE`, owner).Scan(&locked); err != nil {
		return "", err
	}
	var id string
	err = tx.QueryRow(ctx, `SELECT id FROM submissions WHERE owner=$1 AND project=$2 AND start_s=$3 AND end_s=$4`, owner, projectID, start, end).Scan(&id)
	if err == nil {
		return id, tx.Commit(ctx)
	}
	if !errors.Is(err, pgx.ErrNoRows) {
		return "", err
	}
	var label, repository string
	if err := tx.QueryRow(ctx, `SELECT label,repository FROM projects WHERE id=$1 AND member_id=$2`, projectID, owner).Scan(&label, &repository); err != nil {
		return "", err
	}
	if commit != "" {
		repo, _, valid := splitCommitLink(commit)
		if !valid || repo != repository {
			return "", errCommitLink
		}
	}
	var reviewer int64
	if err := tx.QueryRow(ctx, `SELECT r.member_id FROM reviewers r JOIN members m ON m.id=r.member_id WHERE m.handle=$1 AND m.id<>$2`, reviewerHandle, owner).Scan(&reviewer); err != nil {
		return "", err
	}
	var openClaims int
	if err := tx.QueryRow(ctx, `SELECT count(*) FROM submissions WHERE owner=$1 AND frozen_at > now()-interval '30 days'`, owner).Scan(&openClaims); err != nil {
		return "", err
	}
	if openClaims >= 32 {
		return "", errClaimTooLarge
	}
	_, data, err := readIntervals(ctx, tx, owner, start, min(end, now))
	if err != nil {
		return "", err
	}
	ranges, err := orderedWindows(exclusiveSpans(data), projectID)
	if err != nil {
		return "", err
	}
	if len(ranges) == 0 {
		return "", errEmptyClaim
	}
	draws, err := selectSamples(ranges, rand.Reader)
	if err != nil {
		return "", err
	}
	if err := tx.QueryRow(ctx, `INSERT INTO submissions (owner,project,reviewer,start_s,end_s,project_label,commit_url,sample_policy,sample_draws,
		policy_version,rate_human,rate_directed,rate_unattended) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING id`,
		owner, projectID, reviewer, start, end, label, commit, sampleBySeconds, draws, currentPolicy.Version, currentPolicy.Human,
		currentPolicy.Directed, currentPolicy.Unattended).Scan(&id); err != nil {
		return "", err
	}
	if _, err := tx.CopyFrom(ctx, pgx.Identifier{"submitted_ranges"},
		[]string{"submission", "position", "start_s", "end_s", "human_supported", "sample"},
		pgx.CopyFromSlice(len(ranges), func(i int) ([]any, error) {
			p := ranges[i]
			return []any{id, p.Position, p.StartS, p.EndS, p.Human, p.Sample}, nil
		})); err != nil {
		return "", err
	}
	return id, tx.Commit(ctx)
}

func (a *application) viewSubmission(w http.ResponseWriter, r *http.Request) {
	viewer, ok := a.requireAccount(w, r)
	if !ok {
		return
	}
	id := r.PathValue("id")
	if !uuidPattern.MatchString(id) {
		http.NotFound(w, r)
		return
	}
	ctx := r.Context()
	tx, err := a.db.BeginTx(ctx, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		reviewUnavailable(w)
		return
	}
	defer tx.Rollback(ctx)
	claim := claimView{ID: id, RangeGroups: [2]rangeGroup{{Sampled: true}, {}}}
	err = tx.QueryRow(ctx, `SELECT s.project_label,coalesce(m.handle,''),s.commit_url,s.owner=$1,
		coalesce((`+originalAccess+` AND s.decision_at IS NULL) OR (`+appealAccess+` AND s.appeal_decided_at IS NULL),false),
		s.grant_expires,s.decision_reason,s.appeal_reason,s.sample_policy,s.frozen_at,s.start_s,s.end_s,s.sample_draws,
		s.commit_checked_at,s.commit_git_date,s.evidence_revision,s.ai_use,s.builder_note,
		`+claimStatus+`,coalesce(m2.handle,''),s.appeal_decision_reason,s.appeal_decided_at IS NOT NULL,
		CASE WHEN s.appeal_grant_expires>now() THEN s.appeal_grant_expires END,
		(s.grant_expires>now() AND s.revoked_at IS NULL) IS TRUE, coalesce(`+appealAccess+`,false),
		s.appeal_decided_at IS NULL AND (s.appeal_reviewer IS NULL OR s.appeal_grant_expires IS NULL OR s.appeal_grant_expires<=now()),
		s.appeal_grant_revision,s.policy_version,s.rate_human,s.rate_directed,s.rate_unattended,s.decision_at IS NOT NULL
		FROM submissions s LEFT JOIN members m ON m.id=coalesce(s.decision_reviewer,s.reviewer)
		LEFT JOIN members m2 ON m2.id=s.appeal_reviewer
		WHERE s.id=$2 AND (s.owner=$1 OR `+originalAccess+` OR `+appealAccess+`)`,
		viewer.ID, id).Scan(&claim.Project, &claim.Reviewer, &claim.Commit, &claim.Owner, &claim.CanDecide, &claim.Grant,
		&claim.Decision, &claim.Appeal, &claim.SamplePolicy, &claim.FrozenAt, &claim.WindowStart, &claim.WindowEnd, &claim.SampleDraws,
		&claim.CommitChecked, &claim.CommitDate, &claim.EvidenceRevision, &claim.AIUse, &claim.BuilderNote, &claim.Status,
		&claim.AppealReviewer, &claim.AppealDecision, &claim.Appealed, &claim.AppealGrant, &claim.CanWithdraw,
		&claim.ReviewingAppeal, &claim.CanShareAppeal, &claim.AppealGrantRevision, &claim.Policy.Version, &claim.Policy.Human,
		&claim.Policy.Directed, &claim.Policy.Unattended, &claim.Decided)
	if errors.Is(err, pgx.ErrNoRows) {
		http.NotFound(w, r)
		return
	}
	if err != nil {
		reviewUnavailable(w)
		return
	}
	if !claim.Owner && !claim.ReviewingAppeal {
		claim.Appeal, claim.AppealReviewer, claim.AppealDecision = "", "", ""
		claim.AppealGrant = nil
		claim.Appealed = false
		if claim.Decision != "" {
			claim.Status = "Decided"
		}
	}
	rows, err := tx.Query(ctx, `SELECT position,start_s,end_s,human_supported,sample
		FROM submitted_ranges WHERE submission=$1 ORDER BY position`, id)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	ranges, err := pgx.CollectRows(rows, func(row pgx.CollectableRow) (rangeView, error) {
		var data rangeView
		err := row.Scan(&data.Position, &data.StartS, &data.EndS, &data.Human, &data.Sample)
		return data, err
	})
	if err != nil {
		reviewUnavailable(w)
		return
	}
	rows, err = tx.Query(ctx, `SELECT position,start_s,end_s FROM submitted_runs WHERE submission=$1 ORDER BY position`, id)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	claim.Runs, err = pgx.CollectRows(rows, func(row pgx.CollectableRow) (rangeView, error) {
		var data rangeView
		err := row.Scan(&data.Position, &data.StartS, &data.EndS)
		return data, err
	})
	if err != nil {
		reviewUnavailable(w)
		return
	}
	first, latest, err := decisionRounds(ctx, tx, id)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	// The first reviewer keeps seeing their own decision. Only the builder and the appeal reviewer see an appeal.
	if !claim.Owner && !claim.ReviewingAppeal {
		latest = first
	}
	claim.Breakdown = joined(latest)
	claim.Totals, claim.FirstTotals = totalCredit(latest, claim.Policy), totalCredit(first, claim.Policy)
	claim.Approved, claim.InitialApproved = claim.Totals.ApprovedHuman(), claim.FirstTotals.ApprovedHuman()
	for _, list := range [][]rangeView{ranges, claim.Runs} {
		for i := range list {
			list[i].Approved, list[i].InitiallyApproved = overlapsCredit(latest, list[i]), overlapsCredit(first, list[i])
		}
	}
	evidence, err := tx.Query(ctx, `SELECT position,editor_count,interaction_count,agent_starts,agent_stops,timeline_seconds
		FROM sample_evidence WHERE submission=$1`, id)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	entries, err := pgx.CollectRows(evidence, pgx.RowToStructByPos[evidenceCounts])
	if err != nil {
		reviewUnavailable(w)
		return
	}
	claim.HasEvidence = len(entries) != 0
	for _, entry := range entries {
		if entry.Position > 0 && entry.Position <= len(ranges) {
			ranges[entry.Position-1].Evidence = &entry
		}
	}
	for _, part := range ranges {
		claim.Claimed += part.Seconds()
		if part.Human {
			claim.DirectSeconds += part.Seconds()
		}
		switch part.Sample {
		case "random":
			claim.RandomSeconds += part.Seconds()
		case "lower coverage":
			claim.LowerCoverageSeconds += part.Seconds()
		}
		group := &claim.RangeGroups[0]
		if part.Sample == "" {
			group = &claim.RangeGroups[1]
		}
		group.Ranges = append(group.Ranges, part)
	}
	loops, err := readLoops(ctx, tx, id)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	claim.Loops, claim.StruggleSeconds = viewLoops(loops, ranges)
	for i := range claim.RangeGroups {
		annotate(claim.RangeGroups[i].Ranges, claim.Loops)
	}
	if err := tx.Commit(ctx); err != nil {
		reviewUnavailable(w)
		return
	}
	if claim.Owner && claim.CommitChecked == nil {
		switch r.URL.Query().Get("commit-check") {
		case "missing":
			claim.CommitCheckMessage = "GitHub did not return a public commit at this link. You can still share it for manual review."
		case "unavailable":
			claim.CommitCheckMessage = "GitHub could not be reached or limited the check. Try again later or share the link for manual review."
		case "changed":
			claim.CommitCheckMessage = "The submission changed during the check. Review the evidence shown here."
		}
	}
	claim.PreviewChanged = claim.Owner && claim.Status == "Awaiting consent" && r.URL.Query().Get("evidence-changed") == "1"
	render(w, "claim", claim)
}

func validNote(note string) bool {
	return utf8.ValidString(note) && note != "" && utf8.RuneCountInString(note) <= 1000 &&
		strings.IndexFunc(note, func(r rune) bool { return unicode.IsControl(r) && r != '\n' && r != '\r' && r != '\t' }) < 0
}

func (a *application) changeSubmission(w http.ResponseWriter, r *http.Request) {
	viewer, ok := a.requireAccount(w, r)
	if !ok || !readForm(w, r) {
		return
	}
	id := r.PathValue("id")
	if !uuidPattern.MatchString(id) {
		http.NotFound(w, r)
		return
	}
	ctx := r.Context()
	var err error
	switch r.PostForm.Get("action") {
	case "check-commit":
		a.checkCommit(w, r, id, viewer.ID)
		return
	case "attach":
		err = a.attachEvidence(ctx, id, viewer.ID, r.PostForm.Get("packet"))
	case "remove-evidence":
		err = a.removeEvidence(ctx, id, viewer.ID)
	case "attach-runs":
		err = a.attachRuns(ctx, id, viewer.ID, r.PostForm.Get("packet"))
	case "remove-runs":
		err = a.removeRuns(ctx, id, viewer.ID)
	case "remove-loops":
		err = a.removeLoops(ctx, id, viewer.ID)
	case "ai-use":
		choice := r.PostForm.Get("ai-use")
		if len(r.PostForm["ai-use"]) != 1 || (choice != "" && choice != "none" && choice != "used" && choice != "outside") {
			err = errReviewInput
			break
		}
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET ai_use=$3,
			evidence_revision=evidence_revision+CASE WHEN ai_use<>$3 THEN 1 ELSE 0 END
			WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL`, id, viewer.ID, choice)
	case "builder-note":
		note := strings.TrimSpace(r.PostForm.Get("note"))
		if len(r.PostForm["note"]) != 1 || (note != "" && !validNote(note)) {
			err = errReviewInput
			break
		}
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET builder_note=$3,
			evidence_revision=evidence_revision+CASE WHEN builder_note<>$3 THEN 1 ELSE 0 END
			WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL`, id, viewer.ID, note)
	case "grant":
		revision, parseErr := strconv.ParseInt(r.PostForm.Get("revision"), 10, 64)
		if r.PostForm.Get("consent") != "yes" || parseErr != nil || revision < 0 {
			err = errReviewInput
			break
		}
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET grant_expires=now()+interval '7 days'
			WHERE id=$1 AND owner=$2 AND reviewer IS NOT NULL AND grant_expires IS NULL AND revoked_at IS NULL AND evidence_revision=$3`,
			id, viewer.ID, revision)
		if errors.Is(err, errReviewScope) {
			var changed bool
			err = a.db.QueryRow(ctx, `SELECT evidence_revision<>$3 FROM submissions
				WHERE id=$1 AND owner=$2 AND reviewer IS NOT NULL AND grant_expires IS NULL AND revoked_at IS NULL`,
				id, viewer.ID, revision).Scan(&changed)
			if err == nil {
				if changed {
					http.Redirect(w, r, "/submissions/"+id+"?evidence-changed=1", http.StatusSeeOther)
					return
				}
				err = errReviewScope
			}
		}
	case "withdraw":
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET revoked_at=now() WHERE id=$1 AND owner=$2 AND grant_expires IS NOT NULL AND revoked_at IS NULL`, id, viewer.ID)
	case "appeal":
		note := strings.TrimSpace(r.PostForm.Get("reason"))
		if !validNote(note) {
			err = errReviewInput
			break
		}
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET appeal_reason=$3 WHERE id=$1 AND owner=$2 AND decision_at IS NOT NULL AND appeal_reason=''`, id, viewer.ID, note)
	case "share-appeal":
		handle := strings.TrimSpace(r.PostForm.Get("reviewer"))
		revision, parseErr := strconv.ParseInt(r.PostForm.Get("appeal-revision"), 10, 64)
		if r.PostForm.Get("consent") != "yes" || parseErr != nil || revision < 0 || !handlePattern.MatchString(handle) || handle == viewer.Handle {
			err = errReviewInput
			break
		}
		err = a.updateOwnClaim(ctx, `UPDATE submissions s SET appeal_reviewer=m.id,
			appeal_grant_expires=least(now()+interval '7 days',s.frozen_at+interval '2160 hours'),
			appeal_grant_revision=s.appeal_grant_revision+1
			FROM members m JOIN reviewers r ON m.id=r.member_id
			WHERE s.id=$1 AND s.owner=$2 AND m.handle=$3 AND m.id<>s.owner AND m.id IS DISTINCT FROM s.reviewer
			AND m.id IS DISTINCT FROM s.decision_reviewer AND s.decision_at IS NOT NULL AND s.appeal_reason<>''
			AND s.appeal_decided_at IS NULL AND s.frozen_at>now()-interval '2160 hours' AND s.appeal_grant_revision=$4
			AND (s.appeal_reviewer IS NULL OR s.appeal_grant_expires IS NULL OR s.appeal_grant_expires<=now())`, id, viewer.ID, handle, revision)
	case "withdraw-appeal":
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET appeal_grant_expires=NULL WHERE id=$1 AND owner=$2
			AND appeal_grant_expires>now()`, id, viewer.ID)
	case "decide", "decide-appeal":
		reason := strings.TrimSpace(r.PostForm.Get("reason"))
		if !validNote(reason) {
			err = errReviewInput
			break
		}
		var appealRevision int64
		if r.PostForm.Get("action") == "decide-appeal" {
			revision, parseErr := strconv.ParseInt(r.PostForm.Get("appeal-revision"), 10, 64)
			if parseErr != nil || revision <= 0 {
				err = errReviewInput
				break
			}
			appealRevision = revision
		}
		input, parseErr := readDecision(r.PostForm)
		if parseErr != nil {
			err = parseErr
			break
		}
		err = a.decide(ctx, id, viewer.ID, input, reason, appealRevision)
	default:
		err = errReviewInput
	}
	switch {
	case errors.Is(err, errReviewScope), errors.Is(err, pgx.ErrNoRows):
		http.NotFound(w, r)
	case errors.Is(err, errReviewInput):
		message := "Check the submission form"
		if detail, found := strings.CutPrefix(err.Error(), errReviewInput.Error()+": "); found {
			message += ": " + detail
		}
		http.Error(w, message, http.StatusBadRequest)
	case errors.Is(err, errAwardConflict):
		http.Error(w, "Some selected time was already approved in another submission. Review the selected ranges.", http.StatusConflict)
	case err != nil:
		reviewUnavailable(w)
	default:
		http.Redirect(w, r, "/submissions/"+id, http.StatusSeeOther)
	}
}

func (a *application) updateOwnClaim(ctx context.Context, sql string, args ...any) error {
	result, err := a.db.Exec(ctx, sql, args...)
	if err == nil && result.RowsAffected() != 1 {
		return errReviewScope
	}
	return err
}

// decisionRounds returns the first decision's segments and the ones in force now, which an appeal replaces.
func decisionRounds(ctx context.Context, tx pgx.Tx, id string) (first, latest []segment, err error) {
	rows, err := tx.Query(ctx, `SELECT g.round,g.start_s,g.end_s,g.work_type,g.from_run,g.outcome,
		CASE WHEN s.appeal_decided_at IS NULL THEN 1 ELSE 2 END
		FROM award_segments g JOIN submissions s ON s.id=g.submission WHERE g.submission=$1 ORDER BY g.start_s`, id)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var round, current int
		var part segment
		if err := rows.Scan(&round, &part.StartS, &part.EndS, &part.WorkType, &part.Run, &part.Outcome, &current); err != nil {
			return nil, nil, err
		}
		if round == 1 {
			first = append(first, part)
		}
		if round == current {
			latest = append(latest, part)
		}
	}
	return first, latest, rows.Err()
}

func overlapsCredit(segments []segment, part rangeView) bool {
	for _, s := range segments {
		if creditable(s.WorkType) && s.StartS < part.EndS && s.EndS > part.StartS {
			return true
		}
	}
	return false
}

func readBounds(ctx context.Context, tx pgx.Tx, table, id string) (map[int]bounds, error) {
	rows, err := tx.Query(ctx, `SELECT position,start_s,end_s FROM `+table+` WHERE submission=$1`, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := map[int]bounds{}
	for rows.Next() {
		var position int
		var part bounds
		if err := rows.Scan(&position, &part.StartS, &part.EndS); err != nil {
			return nil, err
		}
		result[position] = part
	}
	return result, rows.Err()
}

func (a *application) decide(ctx context.Context, id string, reviewer int64, input decisionInput, reason string, appealRevision int64) error {
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	appeal := appealRevision > 0
	var owner, locked int64
	if err := tx.QueryRow(ctx, `SELECT owner FROM submissions WHERE id=$1 AND owner<>$2
		AND CASE WHEN $3 THEN appeal_reviewer=$2 ELSE reviewer=$2 END`, id, reviewer, appeal).Scan(&owner); err != nil {
		return err
	}
	if err := tx.QueryRow(ctx, `SELECT id FROM members WHERE id=$1 FOR UPDATE`, owner).Scan(&locked); err != nil {
		return err
	}
	update := `UPDATE submissions SET decision_at=now(),decision_reason=$3,decision_reviewer=$2 WHERE id=$1 AND reviewer=$2
		AND grant_expires>clock_timestamp() AND revoked_at IS NULL AND decision_at IS NULL`
	args := []any{id, reviewer, reason}
	round := 1
	if appeal {
		round = 2
		update = `UPDATE submissions SET appeal_decided_at=now(),appeal_decision_reason=$3 WHERE id=$1 AND appeal_reviewer=$2
			AND appeal_grant_expires>clock_timestamp() AND appeal_decided_at IS NULL AND decision_at IS NOT NULL
			AND reviewer IS DISTINCT FROM $2 AND decision_reviewer IS DISTINCT FROM $2 AND appeal_grant_revision=$4`
		args = append(args, appealRevision)
	}
	result, err := tx.Exec(ctx, update, args...)
	if err != nil {
		return err
	}
	if result.RowsAffected() != 1 {
		return errReviewScope
	}
	var policy creditPolicy
	if err := tx.QueryRow(ctx, `SELECT policy_version,rate_human,rate_directed,rate_unattended FROM submissions WHERE id=$1`, id).
		Scan(&policy.Version, &policy.Human, &policy.Directed, &policy.Unattended); err != nil {
		return err
	}
	ranges, err := readBounds(ctx, tx, "submitted_ranges", id)
	if err != nil {
		return err
	}
	runs, err := readBounds(ctx, tx, "submitted_runs", id)
	if err != nil {
		return err
	}
	segments, err := input.segments(policy, ranges, runs)
	if err != nil {
		return err
	}
	// Each instant gets at most one award, across every claim, project and device. A first decision and its
	// appeal are the same claim, and only the decision in force counts for other claims.
	var starts, ends []int64
	for _, part := range segments {
		if creditable(part.WorkType) {
			starts, ends = append(starts, part.StartS), append(ends, part.EndS)
		}
	}
	var conflicts bool
	if err := tx.QueryRow(ctx, `SELECT EXISTS(SELECT 1 FROM unnest($3::bigint[],$4::bigint[]) AS wanted(start_s,end_s)
		JOIN award_segments g ON g.owner=$1 AND g.submission<>$2 AND g.start_s<wanted.end_s AND g.end_s>wanted.start_s
		AND g.work_type IN ('human','directed','unattended')
		JOIN submissions s ON s.id=g.submission AND g.round=CASE WHEN s.appeal_decided_at IS NULL THEN 1 ELSE 2 END)`,
		owner, id, starts, ends).Scan(&conflicts); err != nil {
		return err
	}
	if conflicts {
		return errAwardConflict
	}
	if _, err := tx.CopyFrom(ctx, pgx.Identifier{"award_segments"},
		[]string{"submission", "owner", "round", "start_s", "end_s", "work_type", "from_run", "outcome"},
		pgx.CopyFromSlice(len(segments), func(i int) ([]any, error) {
			part := segments[i]
			return []any{id, owner, round, part.StartS, part.EndS, part.WorkType, part.Run, part.Outcome}, nil
		})); err != nil {
		return err
	}
	if err := tx.Commit(ctx); err != nil {
		return fmt.Errorf("persist decision: %w", err)
	}
	return nil
}
