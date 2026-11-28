// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"bytes"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net/http"
	"slices"
	"strings"

	"github.com/jackc/pgx/v5"
)

func pairingKey(r *http.Request) ([]byte, bool) {
	code, found := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	if !found || !secretPattern.MatchString(code) {
		return nil, false
	}
	return digest(code), true
}

func (a *application) previewPairing(w http.ResponseWriter, r *http.Request) {
	key, ok := pairingKey(r)
	if !ok {
		http.Error(w, "Invalid or expired pairing code", http.StatusUnauthorized)
		return
	}
	type choice struct {
		ID    string `json:"id"`
		Label string `json:"label"`
	}
	result := struct {
		Handle   string   `json:"handle"`
		Projects []choice `json:"projects"`
	}{Projects: make([]choice, 0)}
	rows, err := a.db.Query(r.Context(), `SELECT m.handle,coalesce(p.id::text,''),coalesce(p.label,'')
		FROM pairing_codes c JOIN members m ON m.id=c.member_id
		LEFT JOIN projects p ON p.member_id=m.id WHERE c.digest=$1 AND c.expires_at>now()
		AND c.redeemed_digest IS NULL ORDER BY p.label LIMIT 501`, key)
	if err != nil {
		http.Error(w, "Pairing unavailable", http.StatusServiceUnavailable)
		return
	}
	defer rows.Close()
	for rows.Next() {
		var item choice
		if err := rows.Scan(&result.Handle, &item.ID, &item.Label); err != nil {
			http.Error(w, "Pairing unavailable", http.StatusServiceUnavailable)
			return
		}
		if item.ID != "" {
			result.Projects = append(result.Projects, item)
		}
	}
	if rows.Err() != nil {
		http.Error(w, "Pairing unavailable", http.StatusServiceUnavailable)
		return
	}
	if result.Handle == "" {
		http.Error(w, "Invalid, used, or expired pairing code", http.StatusUnauthorized)
		return
	}
	if len(result.Projects) > 500 {
		http.Error(w, "Too many projects for dashboard pairing", http.StatusConflict)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(result)
}

func (a *application) redeemPairing(w http.ResponseWriter, r *http.Request) {
	code, ok := pairingKey(r)
	if !ok {
		http.Error(w, "Invalid or expired pairing code", http.StatusUnauthorized)
		return
	}
	var body struct {
		DeviceDigest string   `json:"device_digest"`
		Projects     []string `json:"projects"`
	}
	if !decodeJSON(w, r, 16*1024, &body) {
		return
	}
	key, err := hex.DecodeString(body.DeviceDigest)
	if err != nil || len(key) != 32 {
		http.Error(w, "Invalid device identity", http.StatusBadRequest)
		return
	}
	if len(body.Projects) == 0 || len(body.Projects) > 100 {
		http.Error(w, "Choose up to 100 account projects", http.StatusBadRequest)
		return
	}
	slices.Sort(body.Projects)
	for i, project := range body.Projects {
		if !uuidPattern.MatchString(project) || i > 0 && project == body.Projects[i-1] {
			http.Error(w, "Invalid account projects", http.StatusBadRequest)
			return
		}
	}
	switch err := a.redeemDevice(r.Context(), code, key, body.Projects); {
	case errors.Is(err, pgx.ErrNoRows):
		http.Error(w, "Invalid, used, or expired pairing code", http.StatusUnauthorized)
	case errors.Is(err, errDeviceLimit):
		http.Error(w, "Revoke a device before pairing another", http.StatusConflict)
	case errors.Is(err, errSyncProject):
		http.Error(w, "Unknown project for this account", http.StatusBadRequest)
	case err != nil:
		http.Error(w, "Pairing unavailable", http.StatusServiceUnavailable)
	default:
		w.WriteHeader(http.StatusNoContent)
	}
}

func (a *application) redeemDevice(ctx context.Context, code, key []byte, projects []string) error {
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var owner int64
	if err := tx.QueryRow(ctx, `SELECT m.id FROM members m JOIN pairing_codes c ON c.member_id=m.id
		WHERE c.digest=$1 AND c.expires_at>now() FOR UPDATE OF m`, code).Scan(&owner); err != nil {
		return err
	}
	var label string
	var redeemed []byte
	if err := tx.QueryRow(ctx, `SELECT label,redeemed_digest FROM pairing_codes
		WHERE member_id=$1 AND digest=$2 AND expires_at>now() FOR UPDATE`, owner, code).Scan(&label, &redeemed); err != nil {
		return err
	}
	if len(redeemed) != 0 {
		if !bytes.Equal(redeemed, key) {
			return pgx.ErrNoRows
		}
		var active bool
		if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM devices WHERE member_id=$1 AND digest=$2
			AND revoked_at IS NULL AND project_scope=$3::text[]::uuid[])`, owner, key, projects).Scan(&active); err != nil {
			return err
		}
		if !active {
			return pgx.ErrNoRows
		}
		return tx.Commit(ctx)
	}
	var count int
	if err := tx.QueryRow(ctx, `SELECT count(*) FROM projects WHERE member_id=$1 AND id=ANY($2::text[]::uuid[])`,
		owner, projects).Scan(&count); err != nil {
		return err
	}
	if count != len(projects) {
		return errSyncProject
	}
	if err := insertDevice(ctx, tx, owner, label, key, projects); err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, `UPDATE pairing_codes SET redeemed_digest=$2 WHERE member_id=$1`, owner, key); err != nil {
		return err
	}
	return tx.Commit(ctx)
}
