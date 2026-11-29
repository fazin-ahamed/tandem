// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

// A problem loop is a failing check being worked through. The builder's recorder reports each run of the check and
// what changed before it. All time shown with a loop comes from the claim's frozen ledger, never from the packet.
const (
	maxLoops     = 50
	maxLoopRuns  = 40
	maxLoopsBody = 256 << 10
)

// A tool is a short name such as "npm test". The pattern keeps paths and command lines out.
var toolPattern = regexp.MustCompile(`^[a-z][a-z0-9-]{0,15}( [a-z][a-z-]{0,15})?$`)

type loopRun struct {
	AtS     int64  `json:"at_s"`
	Result  string `json:"result"`
	By      string `json:"by"`
	Edits   int    `json:"edits"`
	Prompts int    `json:"prompts"`
	Agent   bool   `json:"agent"`
}

type problemLoop struct {
	Tool    string    `json:"tool"`
	Outcome string    `json:"outcome"`
	Runs    []loopRun `json:"runs"`
}

type loopsPacket struct {
	Kind       string        `json:"kind"`
	Version    int           `json:"version"`
	Submission string        `json:"submission"`
	Loops      []problemLoop `json:"loops"`
}

// An attempt is a change followed by a run of the check. It is the builder's when they did part of it.
func (r loopRun) Attempt() bool { return r.Edits > 0 || r.Prompts > 0 || r.Agent }
func (r loopRun) Yours() bool {
	return r.Attempt() && (r.Edits > 0 || r.Prompts > 0 || r.By == "you")
}
func (r loopRun) Time() string { return time.Unix(r.AtS, 0).UTC().Format("15:04:05") }

// Story says what happened before a run and who ran it.
func (r loopRun) Story(first bool) string {
	result := map[string]string{"fail": "Failed", "pass": "Passed", "ran": "Ran, result unknown"}[r.Result]
	by := map[string]string{"you": "builder ran it", "agent": "agent ran it", "unclear": "unclear who ran it"}[r.By]
	if first {
		return result + " first, " + by
	}
	var changes []string
	if r.Edits > 0 {
		changes = append(changes, "hand edits")
	}
	if r.Prompts == 1 {
		changes = append(changes, "1 prompt")
	} else if r.Prompts > 1 {
		changes = append(changes, strconv.Itoa(r.Prompts)+" prompts")
	}
	if r.Agent {
		changes = append(changes, "agent work")
	}
	if len(changes) == 0 {
		return result + " after no change, " + by
	}
	return result + " after " + strings.Join(changes, " and ") + ", " + by
}

func (p problemLoop) valid(start, end int64) bool {
	if !toolPattern.MatchString(p.Tool) || len(p.Runs) < 1 || len(p.Runs) > maxLoopRuns ||
		(p.Outcome != "solved" && p.Outcome != "open") || p.Runs[0].Result != "fail" ||
		(p.Outcome == "solved" && p.Runs[len(p.Runs)-1].Result != "pass") {
		return false
	}
	previous := start
	for _, run := range p.Runs {
		if run.AtS < previous || run.AtS >= end || run.Edits < 0 || run.Edits > 10_000 || run.Prompts < 0 ||
			run.Prompts > 10_000 || !slices.Contains([]string{"fail", "pass", "ran"}, run.Result) ||
			!slices.Contains([]string{"you", "agent", "unclear"}, run.By) {
			return false
		}
		previous = run.AtS
	}
	return true
}

// loopView is a loop as the review page shows it.
type loopView struct {
	problemLoop
	Attempts, YourAttempts int
	LedgerSeconds          int64
	Samples                []int
}

func (v loopView) StartTime() string {
	return time.Unix(v.Runs[0].AtS, 0).UTC().Format("Jan 02, 15:04")
}
func (v loopView) EndTime() string {
	return time.Unix(v.Runs[len(v.Runs)-1].AtS, 0).UTC().Format("15:04")
}
func (v loopView) AgentOnly() bool { return v.Attempts > 0 && v.YourAttempts == 0 }
func (v loopView) Badge() string {
	state := "Left open"
	if v.Outcome == "solved" {
		state = "Solved"
	}
	if v.AgentOnly() {
		return state + " by the agent alone"
	}
	return state
}
func (v loopView) Class() string {
	if v.AgentOnly() {
		return "agent"
	}
	return v.Outcome
}

// viewLoops measures each loop against the frozen ledger. It also returns the ledger seconds inside loops with at
// least one attempt of the builder's, counting a second once however many loops cover it.
func viewLoops(loops []problemLoop, ledger []rangeView) ([]loopView, int64) {
	views := make([]loopView, 0, len(loops))
	var spans []bounds
	for _, loop := range loops {
		view := loopView{problemLoop: loop}
		for _, run := range loop.Runs[1:] {
			if run.Attempt() {
				view.Attempts++
			}
			if run.Yours() {
				view.YourAttempts++
			}
		}
		left, right := loop.Runs[0].AtS, loop.Runs[len(loop.Runs)-1].AtS
		for _, part := range ledger {
			if overlap := min(right, part.EndS) - max(left, part.StartS); overlap > 0 {
				view.LedgerSeconds += overlap
				if view.YourAttempts > 0 {
					spans = append(spans, bounds{max(left, part.StartS), min(right, part.EndS)})
				}
				if part.Sample != "" {
					view.Samples = append(view.Samples, part.Position)
				}
			}
		}
		views = append(views, view)
	}
	slices.SortFunc(spans, func(a, b bounds) int { return int(a.StartS - b.StartS) })
	var total, end int64
	for _, span := range spans {
		if span.EndS > end {
			total += span.EndS - max(span.StartS, end)
			end = span.EndS
		}
	}
	return views, total
}

// annotate tells the reviewer which problem loops ran during each range. A loop's changes happened somewhere
// between its runs, so this names the loop and leaves the judgment to the reviewer.
func annotate(ranges []rangeView, loops []loopView) {
	for i := range ranges {
		ranges[i].Loops = nil
		for _, loop := range loops {
			if loop.Runs[0].AtS >= ranges[i].EndS || loop.Runs[len(loop.Runs)-1].AtS < ranges[i].StartS {
				continue
			}
			line := "During a " + loop.Tool + " problem (" + loop.StartTime() + "): " + strconv.Itoa(loop.YourAttempts) +
				" of " + strconv.Itoa(loop.Attempts) + " attempts by the builder"
			var inside []string
			for index, run := range loop.Runs {
				if run.AtS >= ranges[i].StartS && run.AtS < ranges[i].EndS {
					inside = append(inside, run.Time()+" "+strings.ToLower(run.Story(index == 0)))
				}
			}
			if len(inside) > 0 {
				line += ". In this range: " + strings.Join(inside, "; ")
			}
			ranges[i].Loops = append(ranges[i].Loops, line+".")
		}
	}
}

func readLoops(ctx context.Context, tx pgx.Tx, id string) ([]problemLoop, error) {
	var raw []byte
	if err := tx.QueryRow(ctx, `SELECT loops FROM submissions WHERE id=$1`, id).Scan(&raw); err != nil || raw == nil {
		return nil, err
	}
	var loops []problemLoop
	return loops, json.Unmarshal(raw, &loops)
}

func (a *application) attachLoops(ctx context.Context, id string, owner int64, raw string) error {
	if len(raw) > maxLoopsBody {
		return errReviewInput
	}
	var packet loopsPacket
	decoder := json.NewDecoder(strings.NewReader(raw))
	decoder.DisallowUnknownFields()
	if !json.Valid([]byte(raw)) || decoder.Decode(&packet) != nil || packet.Kind != "loops" || packet.Version != 1 ||
		packet.Submission != id || len(packet.Loops) < 1 || len(packet.Loops) > maxLoops {
		return errReviewInput
	}
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var start, end int64
	err = tx.QueryRow(ctx, `SELECT start_s,end_s FROM submissions
		WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL FOR UPDATE`, id, owner).Scan(&start, &end)
	if errors.Is(err, pgx.ErrNoRows) {
		return errReviewScope
	}
	if err != nil {
		return err
	}
	for _, loop := range packet.Loops {
		if !loop.valid(start, end) {
			return errReviewInput
		}
	}
	encoded, err := json.Marshal(packet.Loops)
	if err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, `UPDATE submissions SET loops=$2, evidence_revision=evidence_revision+1 WHERE id=$1`, id, encoded); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func (a *application) removeLoops(ctx context.Context, id string, owner int64) error {
	return a.updateOwnClaim(ctx, `UPDATE submissions SET loops=NULL, evidence_revision=evidence_revision+1
		WHERE id=$1 AND owner=$2 AND loops IS NOT NULL AND grant_expires IS NULL AND revoked_at IS NULL`, id, owner)
}

// deviceOwner returns the member behind a device key and the projects that key may touch (nil for all of them).
func (a *application) deviceOwner(r *http.Request) (int64, []string, error) {
	token, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	if !ok || !secretPattern.MatchString(token) {
		return 0, nil, pgx.ErrNoRows
	}
	var owner int64
	var scope []string
	err := a.db.QueryRow(r.Context(), `SELECT member_id,project_scope::text[] FROM devices
		WHERE digest=$1 AND revoked_at IS NULL`, digest(token)).Scan(&owner, &scope)
	return owner, scope, err
}

type openClaim struct {
	ID       string           `json:"id"`
	Project  string           `json:"project"`
	Label    string           `json:"label"`
	Reviewer string           `json:"reviewer"`
	StartS   int64            `json:"start_s"`
	EndS     int64            `json:"end_s"`
	Runs     bool             `json:"runs_allowed"`
	Windows  []evidenceWindow `json:"windows"`
}

// openClaims lists the claims a paired recorder can still add evidence to: its owner's, not yet shared.
func (a *application) openClaims(w http.ResponseWriter, r *http.Request) {
	owner, scope, err := a.deviceOwner(r)
	if errors.Is(err, pgx.ErrNoRows) {
		http.Error(w, "Invalid device key", http.StatusUnauthorized)
		return
	}
	if err != nil {
		reviewUnavailable(w)
		return
	}
	rows, err := a.db.Query(r.Context(), `SELECT s.id::text,s.project::text,s.project_label,coalesce(m.handle,''),s.start_s,s.end_s,
		s.policy_version>0,r.position,r.start_s,r.end_s
		FROM (SELECT * FROM submissions WHERE owner=$1 AND grant_expires IS NULL AND revoked_at IS NULL AND decision_at IS NULL
			AND ($2::text[] IS NULL OR project::text=ANY($2)) ORDER BY frozen_at DESC LIMIT 10) s
		LEFT JOIN members m ON m.id=s.reviewer
		JOIN submitted_ranges r ON r.submission=s.id AND r.sample<>''
		ORDER BY s.frozen_at DESC, s.id, r.position`, owner, scope)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	defer rows.Close()
	claims := []*openClaim{}
	for rows.Next() {
		var claim openClaim
		var window evidenceWindow
		if err := rows.Scan(&claim.ID, &claim.Project, &claim.Label, &claim.Reviewer, &claim.StartS, &claim.EndS, &claim.Runs,
			&window.Position, &window.StartS, &window.EndS); err != nil {
			reviewUnavailable(w)
			return
		}
		if len(claims) == 0 || claims[len(claims)-1].ID != claim.ID {
			claims = append(claims, &claim)
		}
		claims[len(claims)-1].Windows = append(claims[len(claims)-1].Windows, window)
	}
	if rows.Err() != nil {
		reviewUnavailable(w)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(map[string]any{"claims": claims})
}

// deviceEvidence takes one evidence packet from a paired recorder. It only adds to a draft: the builder still
// has to open the claim, read it and share it.
func (a *application) deviceEvidence(w http.ResponseWriter, r *http.Request) {
	owner, scope, err := a.deviceOwner(r)
	if errors.Is(err, pgx.ErrNoRows) {
		http.Error(w, "Invalid device key", http.StatusUnauthorized)
		return
	}
	if err != nil {
		reviewUnavailable(w)
		return
	}
	id := r.PathValue("id")
	if !uuidPattern.MatchString(id) {
		http.NotFound(w, r)
		return
	}
	var allowed bool
	if err := a.db.QueryRow(r.Context(), `SELECT EXISTS (SELECT 1 FROM submissions WHERE id=$1 AND owner=$2
		AND grant_expires IS NULL AND revoked_at IS NULL AND decision_at IS NULL
		AND ($3::text[] IS NULL OR project::text=ANY($3)))`, id, owner, scope).Scan(&allowed); err != nil {
		reviewUnavailable(w)
		return
	}
	if !allowed {
		http.NotFound(w, r)
		return
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxLoopsBody))
	if err != nil {
		http.Error(w, "Evidence packet is too large", http.StatusRequestEntityTooLarge)
		return
	}
	var kind struct {
		Kind string `json:"kind"`
	}
	_ = json.Unmarshal(body, &kind)
	attach := a.attachEvidence
	switch kind.Kind {
	case "loops":
		attach = a.attachLoops
	case "unattended":
		attach = a.attachRuns
	}
	switch err := attach(r.Context(), id, owner, string(body)); {
	case errors.Is(err, errReviewInput):
		http.Error(w, "This claim cannot take that evidence packet", http.StatusBadRequest)
	case errors.Is(err, pgx.ErrNoRows), errors.Is(err, errReviewScope):
		http.NotFound(w, r)
	case err != nil:
		reviewUnavailable(w)
	default:
		w.WriteHeader(http.StatusNoContent)
	}
}
