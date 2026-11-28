// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"
)

func TestReferenceWorkload(t *testing.T) {
	if os.Getenv("TANGLE_RUN_SCALE") != "1" {
		t.Skip("set TANGLE_RUN_SCALE=1 to seed the reference workload")
	}
	a := testApplication(t)
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()
	const users = 15_488
	const activeDays = 24
	const secondsPerDay = 1_063
	baseDay := utcDay(time.Now().Unix()) - activeDays*daySeconds
	seed := []struct {
		query string
		args  []any
	}{
		{`INSERT INTO members(handle) SELECT 'builder-'||i FROM generate_series(1,$1::int) i`, []any{users}},
		{`INSERT INTO projects(member_id,label) SELECT id, 'Synthetic project' FROM members`, nil},
		{`INSERT INTO devices(member_id,digest,label) SELECT id,sha256(convert_to(lpad(id::text,43,'b'),'UTF8')),'Synthetic device' FROM members`, nil},
		{`INSERT INTO sessions(digest,member_id,expires_at) SELECT sha256(convert_to(lpad(id::text,43,'a'),'UTF8')),id,now()+interval '1 day' FROM members`, nil},
		{`INSERT INTO sync_days(device_id,day,revision,digest) SELECT id,$1::bigint+day_no*86400,1,'\x00' FROM devices,generate_series(0,23) day_no`, []any{baseDay}},
		{`INSERT INTO intervals(device_id,day,start_s,end_s,project,human_supported)
			SELECT d.id,v.day,v.day+600,v.day+600+$1::int,p.id,true FROM sync_days v
			JOIN devices d ON d.id=v.device_id JOIN projects p USING(member_id)`, []any{secondsPerDay}},
		{`ANALYZE`, nil},
	}
	for _, statement := range seed {
		if _, err := a.db.Exec(ctx, statement.query, statement.args...); err != nil {
			t.Fatal(err)
		}
	}
	var size int64
	if err := a.db.QueryRow(ctx, `SELECT sum(pg_total_relation_size(oid)) FROM pg_class
		WHERE relnamespace = current_schema()::regnamespace AND relkind='r'`).Scan(&size); err != nil {
		t.Fatal(err)
	}
	const requestCount = 3_200
	const workers = 16
	var bounds []string
	for i := 0; i < 8; i++ {
		bounds = append(bounds, fmt.Sprint((baseDay+int64(activeDays-6+i)*daySeconds)*1000))
	}
	path := a.origin + "/v1/dashboard/week?bounds=" + strings.Join(bounds, ",")
	rows, err := a.db.Query(ctx, `SELECT id::text FROM projects ORDER BY member_id LIMIT $1`, requestCount)
	if err != nil {
		t.Fatal(err)
	}
	projects, err := pgx.CollectRows(rows, pgx.RowTo[string])
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("%d users, %d intervals, %.1f tracked hours, %.1f MiB data + indexes", users, users*activeDays,
		float64(users*activeDays*secondsPerDay)/3600, float64(size)/(1<<20))
	for _, mixed := range []bool{false, true} {
		mux := a.routes()
		timings := make([]time.Duration, requestCount)
		var wg sync.WaitGroup
		start := time.Now()
		for worker := 0; worker < workers; worker++ {
			wg.Go(func() {
				for i := worker; i < requestCount; i += workers {
					id := fmt.Sprint(i + 1)
					write := mixed && i%5 == 0
					var request *http.Request
					if write {
						day := baseDay + (activeDays-1)*daySeconds
						body := fmt.Sprintf(`{"days":[{"day":%d,"revision":2,"intervals":[{"start_s":%d,"end_s":%d,"project":%q,"human_supported":true}]}]}`,
							day, day+605, day+605+secondsPerDay, projects[i])
						request = httptest.NewRequestWithContext(ctx, "POST", a.origin+"/v1/sync", strings.NewReader(body))
						request.Header.Set("Authorization", "Bearer "+strings.Repeat("b", 43-len(id))+id)
						request.Header.Set("Content-Type", "application/json")
					} else {
						request = httptest.NewRequestWithContext(ctx, "GET", path, nil)
						request.AddCookie(&http.Cookie{Name: a.cookieName(), Value: strings.Repeat("a", 43-len(id)) + id})
					}
					response := httptest.NewRecorder()
					since := time.Now()
					mux.ServeHTTP(response, request)
					timings[i] = time.Since(since)
					if (write && response.Code != 204) || (!write && (response.Code != 200 || !strings.Contains(response.Body.String(), `1063000`))) {
						t.Errorf("unexpected %s %d: %d %s", request.Method, i, response.Code, response.Body.String())
						return
					}
				}
			})
		}
		wg.Wait()
		elapsed := time.Since(start)
		slices.Sort(timings)
		name := "reads only"
		if mixed {
			name = "80% reads, 20% daily replacements"
		}
		t.Logf("%s: %d requests, %d workers, %.1f requests/s, p50 %s, p95 %s, p99 %s", name, requestCount, workers,
			float64(requestCount)/elapsed.Seconds(), timings[requestCount/2], timings[requestCount*95/100], timings[requestCount*99/100])
	}
}
