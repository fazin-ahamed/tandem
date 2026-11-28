// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

func parseBounds(value string, now int64) ([8]int64, bool) {
	var bounds [8]int64
	if len(value) > 128 {
		return bounds, false
	}
	parts := strings.Split(value, ",")
	if len(parts) != len(bounds) {
		return bounds, false
	}
	for i, part := range parts {
		ms, err := strconv.ParseInt(part, 10, 64)
		if err != nil || ms < 0 || ms%1000 != 0 {
			return bounds, false
		}
		bounds[i] = ms / 1000
		if i > 0 && (bounds[i]-bounds[i-1] < 22*3600 || bounds[i]-bounds[i-1] > 26*3600) {
			return bounds, false
		}
	}
	return bounds, now-37*daySeconds <= bounds[0] && bounds[0] <= now
}

func (a *application) dashboardWeek(w http.ResponseWriter, r *http.Request) {
	owner, err := a.identify(r)
	if errors.Is(err, pgx.ErrNoRows) {
		http.Error(w, "Sign in to view stats", http.StatusUnauthorized)
		return
	}
	if err != nil {
		http.Error(w, "Stats unavailable", http.StatusServiceUnavailable)
		return
	}
	now := time.Now().Unix()
	bounds, ok := parseBounds(r.URL.Query().Get("bounds"), now)
	if !ok {
		http.Error(w, "Invalid week", http.StatusBadRequest)
		return
	}
	floor := max(bounds[0], now-retentionDays*daySeconds)
	ceiling := min(bounds[7], now)
	if floor >= ceiling {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"projects":[]}`))
		return
	}
	projects, intervals, err := readIntervals(r.Context(), a.db, owner.ID, floor, ceiling)
	if err != nil {
		http.Error(w, "Stats unavailable", http.StatusServiceUnavailable)
		return
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(struct {
		Projects []*dailyProject `json:"projects"`
	}{weekTotals(projects, intervals, bounds)})
}

type intervalQuerier interface {
	Query(context.Context, string, ...any) (pgx.Rows, error)
}

func readIntervals(ctx context.Context, db intervalQuerier, owner, floor, ceiling int64) (map[string]*dailyProject, []span, error) {
	rows, err := db.Query(ctx, `SELECT p.id::text,p.label,i.start_s,i.end_s,i.human_supported
		FROM devices d JOIN intervals i ON i.device_id=d.id JOIN projects p ON p.id=i.project AND p.member_id=d.member_id
		WHERE d.member_id=$1 AND i.day >= $2 AND i.day <= $3 AND i.start_s < $4 AND i.end_s > $5`,
		owner, utcDay(floor), utcDay(ceiling), ceiling, floor)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	projects := make(map[string]*dailyProject)
	var intervals []span
	for rows.Next() {
		var interval span
		var label string
		if err := rows.Scan(&interval.Project, &label, &interval.StartS, &interval.EndS, &interval.Human); err != nil {
			return nil, nil, err
		}
		if projects[interval.Project] == nil {
			projects[interval.Project] = &dailyProject{Label: label}
		}
		interval.StartS = max(floor, interval.StartS)
		interval.EndS = min(ceiling, interval.EndS)
		intervals = append(intervals, interval)
	}
	return projects, intervals, rows.Err()
}
