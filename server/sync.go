// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log"
	"mime"
	"net/http"
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

const daySeconds = 86_400
const retentionDays = 30
const maxSyncBody = 512 * 1024

var uuidPattern = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)

type span struct {
	StartS  int64  `json:"start_s"`
	EndS    int64  `json:"end_s"`
	Project string `json:"project"`
	Human   bool   `json:"human_supported"`
}

type syncDay struct {
	Day       int64  `json:"day"`
	Revision  int64  `json:"revision"`
	Intervals []span `json:"intervals"`
}

func utcDay(seconds int64) int64 { return seconds - seconds%daySeconds }

func validateDays(days []syncDay, now int64) bool {
	if len(days) < 1 || len(days) > retentionDays+1 {
		return false
	}
	var previousDay int64 = -1
	for _, day := range days {
		if day.Day <= previousDay || day.Day%daySeconds != 0 || day.Revision <= 0 ||
			day.Day < utcDay(now-retentionDays*daySeconds) || day.Day > utcDay(now) || len(day.Intervals) > 2_000 {
			return false
		}
		previousDay = day.Day
		cursor := day.Day
		for _, interval := range day.Intervals {
			if !uuidPattern.MatchString(interval.Project) || interval.StartS < cursor || interval.EndS <= interval.StartS ||
				interval.EndS > day.Day+daySeconds || interval.EndS > now {
				return false
			}
			cursor = interval.EndS
		}
	}
	return true
}

func decodeJSON(w http.ResponseWriter, r *http.Request, limit int64, value any) bool {
	mediaType, _, _ := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if mediaType != "application/json" {
		http.Error(w, "Use application/json", http.StatusUnsupportedMediaType)
		return false
	}
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, limit))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(value); err != nil {
		http.Error(w, "Invalid JSON body", http.StatusBadRequest)
		return false
	}
	if err := decoder.Decode(new(any)); !errors.Is(err, io.EOF) {
		http.Error(w, "Invalid JSON body", http.StatusBadRequest)
		return false
	}
	return true
}

func (a *application) ingest(w http.ResponseWriter, r *http.Request) {
	token, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	if !ok || !secretPattern.MatchString(token) {
		http.Error(w, "Invalid device key", http.StatusUnauthorized)
		return
	}
	var batch struct {
		Days []syncDay `json:"days"`
	}
	if !decodeJSON(w, r, maxSyncBody, &batch) {
		return
	}
	if !validateDays(batch.Days, time.Now().Unix()) {
		http.Error(w, "Invalid daily intervals", http.StatusBadRequest)
		return
	}
	err := a.saveDays(r.Context(), token, batch.Days)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		http.Error(w, "Invalid device key", http.StatusUnauthorized)
	case errors.Is(err, errSyncProject):
		http.Error(w, "Unknown project for this account", http.StatusBadRequest)
	case errors.Is(err, errSyncRevision):
		http.Error(w, "Stale or conflicting daily revision", http.StatusConflict)
	case err != nil:
		http.Error(w, "Sync temporarily unavailable", http.StatusServiceUnavailable)
	default:
		w.WriteHeader(http.StatusNoContent)
	}
}

var errSyncProject = errors.New("project is outside the account")
var errSyncRevision = errors.New("conflicting revision")

func (a *application) saveDays(ctx context.Context, token string, days []syncDay) error {
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var deviceID int64
	if err := tx.QueryRow(ctx, `SELECT id FROM devices WHERE digest=$1 AND revoked_at IS NULL FOR UPDATE`, digest(token)).Scan(&deviceID); err != nil {
		return err
	}
	rows, err := tx.Query(ctx, `SELECT p.id::text FROM projects p JOIN devices d ON p.member_id=d.member_id
		WHERE d.id=$1 AND (d.project_scope IS NULL OR p.id=ANY(d.project_scope))`, deviceID)
	if err != nil {
		return err
	}
	ids, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		return err
	}
	projects := make(map[string]bool, len(ids))
	for _, id := range ids {
		projects[id] = true
	}
	for _, day := range days {
		if len(day.Intervals) == 0 {
			day.Intervals = nil // Canonicalize empty days before checking idempotency.
		}
		encoded, err := json.Marshal(day)
		if err != nil {
			return err
		}
		checksum := digest(string(encoded))
		var revision int64
		var saved []byte
		err = tx.QueryRow(ctx, `SELECT revision, digest FROM sync_days WHERE device_id=$1 AND day=$2`, deviceID, day.Day).Scan(&revision, &saved)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return err
		}
		if day.Revision == revision && bytes.Equal(saved, checksum) {
			continue
		}
		if day.Revision <= revision {
			return errSyncRevision
		}
		for _, interval := range day.Intervals {
			if !projects[interval.Project] {
				return errSyncProject
			}
		}
		if _, err := tx.Exec(ctx, `INSERT INTO sync_days (device_id,day,revision,digest) VALUES ($1,$2,$3,$4)
			ON CONFLICT (device_id,day) DO UPDATE SET revision=excluded.revision,digest=excluded.digest`, deviceID, day.Day, day.Revision, checksum); err != nil {
			return err
		}
		if _, err := tx.Exec(ctx, `DELETE FROM intervals WHERE device_id=$1 AND day=$2`, deviceID, day.Day); err != nil {
			return err
		}
		if len(day.Intervals) == 0 {
			continue
		}
		_, err = tx.CopyFrom(ctx, pgx.Identifier{"intervals"}, []string{"device_id", "day", "start_s", "end_s", "project", "human_supported"},
			pgx.CopyFromSlice(len(day.Intervals), func(i int) ([]any, error) {
				part := day.Intervals[i]
				return []any{deviceID, day.Day, part.StartS, part.EndS, part.Project, part.Human}, nil
			}))
		if err != nil {
			return err
		}
	}
	return tx.Commit(ctx)
}

func (a *application) expire(ctx context.Context) error {
	for _, statement := range []string{
		`DELETE FROM submissions WHERE frozen_at < now()-interval '2160 hours' OR
			(grant_expires IS NULL AND frozen_at < now()-interval '720 hours')`,
		`DELETE FROM login_codes WHERE expires_at <= now()`,
		`DELETE FROM pairing_codes WHERE expires_at <= now()`,
		`DELETE FROM sessions WHERE expires_at <= now()`,
		`DELETE FROM sync_days WHERE day < floor(extract(epoch FROM now() - interval '720 hours') / 86400)::bigint * 86400`,
		`DELETE FROM devices WHERE revoked_at < now() - interval '720 hours' AND NOT EXISTS (SELECT 1 FROM sync_days WHERE device_id=devices.id)`,
	} {
		if _, err := a.db.Exec(ctx, statement); err != nil {
			return err
		}
	}
	return nil
}

func (a *application) retain(ctx context.Context) {
	ticker := time.NewTicker(time.Hour)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			job, cancel := context.WithTimeout(ctx, 2*time.Minute)
			if err := a.discardDeletedMembers(job); err != nil {
				log.Print("Account deletion journal replay failed")
			}
			if err := a.expire(job); err != nil {
				log.Print("Data retention failed")
			}
			cancel()
		}
	}
}

type change struct {
	At      int64
	Project string
	Active  int
	Human   int
}

type dailyProject struct {
	Label   string   `json:"label"`
	Tracked [7]int64 `json:"tracked_ms"`
	Human   [7]int64 `json:"human_supported_ms"`
}

func exclusiveSpans(intervals []span) []span {
	changes := make([]change, 0, len(intervals)*2)
	for _, interval := range intervals {
		human := 0
		if interval.Human {
			human = 1
		}
		changes = append(changes, change{interval.StartS, interval.Project, 1, human},
			change{interval.EndS, interval.Project, -1, -human})
	}
	slices.SortFunc(changes, func(a, b change) int { return cmp.Compare(a.At, b.At) })
	active := make(map[string]change)
	var output []span
	for i, point := range changes {
		source := active[point.Project]
		source.Active += point.Active
		source.Human += point.Human
		if source.Active == 0 {
			delete(active, point.Project)
		} else {
			active[point.Project] = source
		}
		if i+1 == len(changes) || len(active) != 1 || changes[i+1].At == point.At {
			continue
		}
		for id, evidence := range active {
			current := span{StartS: point.At, EndS: changes[i+1].At, Project: id, Human: evidence.Human > 0}
			if len(output) > 0 {
				last := &output[len(output)-1]
				if last.Project == id && last.Human == current.Human && last.EndS == current.StartS {
					last.EndS = current.EndS
					continue
				}
			}
			output = append(output, current)
		}
	}
	return output
}

func weekTotals(projects map[string]*dailyProject, intervals []span, bounds [8]int64) []*dailyProject {
	for _, interval := range exclusiveSpans(intervals) {
		project := projects[interval.Project]
		for day := 0; day < 7; day++ {
			elapsed := min(bounds[day+1], interval.EndS) - max(bounds[day], interval.StartS)
			if elapsed <= 0 {
				continue
			}
			project.Tracked[day] += elapsed * 1000
			if interval.Human {
				project.Human[day] += elapsed * 1000
			}
		}
	}
	output := make([]*dailyProject, 0, len(projects))
	for _, project := range projects {
		output = append(output, project)
	}
	slices.SortFunc(output, func(a, b *dailyProject) int { return strings.Compare(a.Label, b.Label) })
	return output
}
