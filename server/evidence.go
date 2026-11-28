// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strings"

	"github.com/jackc/pgx/v5"
)

type evidenceWindow struct {
	Position int   `json:"position"`
	StartS   int64 `json:"start_s"`
	EndS     int64 `json:"end_s"`
}

type evidenceCounts struct {
	Position     int              `json:"position"`
	Editor       int              `json:"editor"`
	Interactions int              `json:"interaction"`
	Starts       int              `json:"agent_start"`
	Stops        int              `json:"agent_stop"`
	Seconds      *evidenceSeconds `json:"seconds,omitempty"`
}

type evidenceSeconds struct {
	Supported               int64 `json:"supported"`
	SupportedWithAgent      int64 `json:"supported_with_agent"`
	Inferred                int64 `json:"inferred"`
	InferredWithAgent       int64 `json:"inferred_with_agent"`
	AgentWithoutCountedTime int64 `json:"agent_without_counted_time"`
}

func (s *evidenceSeconds) Covered() int64 {
	return s.Supported + s.SupportedWithAgent + s.Inferred + s.InferredWithAgent + s.AgentWithoutCountedTime
}

func (s *evidenceSeconds) fits(duration int64) bool {
	for _, seconds := range []int64{s.Supported, s.SupportedWithAgent, s.Inferred, s.InferredWithAgent, s.AgentWithoutCountedTime} {
		if seconds < 0 || seconds > duration {
			return false
		}
		duration -= seconds
	}
	return true
}

type evidencePacket struct {
	Version    int              `json:"version"`
	Submission string           `json:"submission"`
	Samples    []evidenceCounts `json:"samples"`
}

func (a *application) evidenceManifest(w http.ResponseWriter, r *http.Request) {
	owner, ok := a.requireAccount(w, r)
	if !ok {
		return
	}
	id := r.PathValue("id")
	if !uuidPattern.MatchString(id) {
		http.NotFound(w, r)
		return
	}
	manifest := struct {
		Version    int              `json:"version"`
		Submission string           `json:"submission"`
		Project    string           `json:"project"`
		Windows    []evidenceWindow `json:"windows"`
	}{Version: 2, Submission: id}
	if r.URL.Query().Get("version") == "1" {
		manifest.Version = 1
	}
	rows, err := a.db.Query(r.Context(), `SELECT s.project::text,r.position,r.start_s,r.end_s
		FROM submissions s JOIN submitted_ranges r ON r.submission=s.id
		WHERE s.id=$1 AND s.owner=$2 AND s.grant_expires IS NULL AND r.sample<>'' ORDER BY r.position`, id, owner.ID)
	if err != nil {
		reviewUnavailable(w)
		return
	}
	defer rows.Close()
	for rows.Next() {
		var window evidenceWindow
		if err := rows.Scan(&manifest.Project, &window.Position, &window.StartS, &window.EndS); err != nil {
			reviewUnavailable(w)
			return
		}
		manifest.Windows = append(manifest.Windows, window)
	}
	if rows.Err() != nil {
		reviewUnavailable(w)
		return
	}
	if len(manifest.Windows) == 0 {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Content-Disposition", `attachment; filename="tandem-evidence-request.json"`)
	_ = json.NewEncoder(w).Encode(manifest)
}

func (a *application) attachEvidence(ctx context.Context, id string, owner int64, raw string) error {
	if len(raw) > 4096 {
		return errReviewInput
	}
	var packet evidencePacket
	decoder := json.NewDecoder(strings.NewReader(raw))
	decoder.DisallowUnknownFields()
	if !json.Valid([]byte(raw)) || decoder.Decode(&packet) != nil || (packet.Version != 1 && packet.Version != 2) || packet.Submission != id ||
		len(packet.Samples) < 1 || len(packet.Samples) > 4 {
		return errReviewInput
	}
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var locked string
	if err := tx.QueryRow(ctx, `SELECT id FROM submissions WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL FOR UPDATE`, id, owner).Scan(&locked); err != nil {
		return err
	}
	seen := make(map[int]bool)
	for _, count := range packet.Samples {
		if count.Position < 1 || count.Position > maxClaimRanges || seen[count.Position] ||
			(packet.Version == 2) != (count.Seconds != nil) {
			return errReviewInput
		}
		seen[count.Position] = true
		for _, value := range []int{count.Editor, count.Interactions, count.Starts, count.Stops} {
			if value < 0 || value > 10_000 {
				return errReviewInput
			}
		}
		var duration int64
		err := tx.QueryRow(ctx, `SELECT end_s-start_s FROM submitted_ranges WHERE submission=$1 AND position=$2 AND sample<>''`,
			id, count.Position).Scan(&duration)
		if errors.Is(err, pgx.ErrNoRows) {
			return errReviewInput
		}
		if err != nil {
			return err
		}
		if count.Seconds != nil && !count.Seconds.fits(duration) {
			return errReviewInput
		}
	}
	if _, err := tx.Exec(ctx, `DELETE FROM sample_evidence WHERE submission=$1`, id); err != nil {
		return err
	}
	for _, count := range packet.Samples {
		if _, err := tx.Exec(ctx, `INSERT INTO sample_evidence (submission,position,editor_count,interaction_count,agent_starts,agent_stops,timeline_seconds)
			VALUES ($1,$2,$3,$4,$5,$6,$7)`, id, count.Position, count.Editor, count.Interactions, count.Starts, count.Stops, count.Seconds); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(ctx, `UPDATE submissions SET evidence_revision=evidence_revision+1 WHERE id=$1`, id); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func (a *application) removeEvidence(ctx context.Context, id string, owner int64) error {
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var locked string
	err = tx.QueryRow(ctx, `SELECT id FROM submissions WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL FOR UPDATE`, id, owner).Scan(&locked)
	if errors.Is(err, pgx.ErrNoRows) {
		return errReviewScope
	}
	if err != nil {
		return err
	}
	result, err := tx.Exec(ctx, `DELETE FROM sample_evidence WHERE submission=$1`, id)
	if err != nil {
		return err
	}
	if result.RowsAffected() > 0 {
		if _, err := tx.Exec(ctx, `UPDATE submissions SET evidence_revision=evidence_revision+1 WHERE id=$1`, id); err != nil {
			return err
		}
	}
	return tx.Commit(ctx)
}
