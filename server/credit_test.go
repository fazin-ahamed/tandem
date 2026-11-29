// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestCreditRoundsOnceOverTheWholeClaim(t *testing.T) {
	segments := []segment{{StartS: 0, EndS: 9, WorkType: "directed"}, {StartS: 20, EndS: 35, WorkType: "unattended"},
		{StartS: 40, EndS: 100, WorkType: "idle"}, {StartS: 100, EndS: 130, WorkType: "context"}}
	totals := totalCredit(segments, currentPolicy)
	// 4.5 s + 1.5 s round down once to 6 s; rounding each piece would give 5 s.
	if totals.Credit() != 6 || totals.ApprovedHuman() != 9 || totals.Unattended != 15 || totals.Context != 30 || totals.UnattendedCredit() != "1.5" {
		t.Fatalf("totals %+v credit %d", totals, totals.Credit())
	}
	if legacy := totalCredit([]segment{{EndS: 300, WorkType: "human"}}, creditPolicy{Human: 10_000}); legacy.Credit() != 300 {
		t.Fatalf("earlier claims count in full: %d", legacy.Credit())
	}
}

func TestReviewerWorkTypes(t *testing.T) {
	ranges := map[int]bounds{1: {0, 300}, 2: {300, 600}}
	runs := map[int]bounds{1: {900, 1500}}
	decide := func(policy creditPolicy, fields ...string) ([]segment, error) {
		form := url.Values{}
		for i := 0; i < len(fields); i += 2 {
			form.Add(fields[i], fields[i+1])
		}
		input, err := readDecision(form)
		if err != nil {
			return nil, err
		}
		return input.segments(policy, ranges, runs)
	}
	got, err := decide(currentPolicy, "split-L1", "3m human; 2m directed", "type-L2", "context", "split-R1", "4m unattended, 6m idle", "outcome-R1", "kept the fix")
	want := "[{0 180 human false } {180 300 directed false } {300 600 context false } {900 1140 unattended true kept the fix} {1140 1500 idle true }]"
	if err != nil || fmt.Sprint(got) != want {
		t.Fatalf("segments %v %v", got, err)
	}
	for name, fields := range map[string][]string{
		"an unattended run needs its project result": {"type-R1", "unattended"},
		"a run can't count as human-led":             {"type-R1", "human"},
		"tracked time can't count as unattended":     {"type-L1", "unattended", "outcome-L1", "x"},
		"a split can't run past its range":           {"split-L1", "6m human"},
		"a split needs lengths and types":            {"split-L1", "human 3m"},
		"one work type or a split":                   {"type-L1", "human", "split-L1", "1m directed"},
		"a tick or a work type":                      {"position", "1", "type-L1", "directed"},
		"unknown ranges":                             {"type-L3", "human"},
		"unknown runs":                               {"type-R2", "idle"},
		"unknown work types":                         {"type-L1", "genius"},
	} {
		if _, err := decide(currentPolicy, fields...); !errors.Is(err, errReviewInput) {
			t.Errorf("%s: %v", name, err)
		}
	}
	legacy := creditPolicy{Human: 10_000}
	if got, err := decide(legacy, "position", "2"); err != nil || len(got) != 1 || got[0].WorkType != "human" {
		t.Fatalf("earlier claim: %v %v", got, err)
	}
	if _, err := decide(legacy, "type-L1", "directed"); !errors.Is(err, errReviewInput) {
		t.Fatalf("earlier claims have one rate: %v", err)
	}
}

// The plan's worked example: 30 min led and 20 min steering, plus a 10 min eligible unattended run, earn 41 min.
func TestWorkedExampleCreditAndAppeal(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	builder, reviewer, second := testLogin(t, a, "bento-builder"), testLogin(t, a, "bento-reviewer"), testLogin(t, a, "second-reviewer")
	if _, err := a.db.Exec(ctx, `INSERT INTO reviewers (member_id) SELECT id FROM members WHERE handle LIKE '%reviewer'`); err != nil {
		t.Fatal(err)
	}
	var owner int64
	if err := a.db.QueryRow(ctx, `SELECT id FROM members WHERE handle='bento-builder'`).Scan(&owner); err != nil {
		t.Fatal(err)
	}
	project := func(label string) (id string) {
		if err := a.db.QueryRow(ctx, `INSERT INTO projects(member_id,label) VALUES ($1,$2) RETURNING id`, owner, label).Scan(&id); err != nil {
			t.Fatal(err)
		}
		return id
	}
	bento, radio := project("Bento Engine"), project("Tiny Radio")
	token := secret()
	if err := a.addDevice(ctx, owner, "Laptop", token); err != nil {
		t.Fatal(err)
	}
	day := utcDay(time.Now().Unix() - 2*daySeconds)
	// 50 minutes tracked on Bento, and ten minutes of Radio work later in the day.
	if err := a.saveDays(ctx, token, []syncDay{{Day: day, Revision: 1, Intervals: []span{
		{StartS: day, EndS: day + 3000, Project: bento, Human: true},
		{StartS: day + 5000, EndS: day + 5600, Project: radio, Human: true}}}}); err != nil {
		t.Fatal(err)
	}
	post := func(path string, session *http.Cookie, form url.Values) (int, string) {
		response := testRequest(a, "POST", path, "application/x-www-form-urlencoded", form.Encode(), a.origin, "", session)
		if response.Code == 303 {
			return 303, response.Header().Get("Location")
		}
		return response.Code, response.Body.String()
	}
	page := func(path string, session *http.Cookie) string {
		response := testRequest(a, "GET", path, "", "", "", "", session)
		if response.Code != 200 {
			t.Fatalf("GET %s: %d", path, response.Code)
		}
		return response.Body.String()
	}
	date := func(s int64) string { return time.Unix(s, 0).UTC().Format(time.DateOnly) }
	freeze := func(project string) string {
		code, location := post("/submissions", builder, url.Values{"project": {project}, "reviewer": {"bento-reviewer"},
			"start": {date(day)}, "end": {date(day + daySeconds)}})
		if code != 303 {
			t.Fatalf("freeze: %d %s", code, location)
		}
		return location
	}
	claim := freeze(bento)
	id := strings.TrimPrefix(claim, "/submissions/")
	if body := page(claim+"/unattended", builder); !strings.Contains(body, `"kind":"unattended"`) || !strings.Contains(body, bento) {
		t.Fatalf("runs request: %s", body)
	}
	packet := func(start, end int64) url.Values {
		return url.Values{"action": {"attach-runs"}, "packet": {fmt.Sprintf(`{"kind":"unattended","version":1,"submission":"%s","runs":[{"start_s":%d,"end_s":%d}]}`, id, start, end)}}
	}
	if code, body := post(claim, builder, packet(day+100, day+200)); code != 400 || !strings.Contains(body, "already tracked as yours") {
		t.Fatalf("a run entirely over your own time: %d %s", code, body)
	}
	// A run reaching into your own time is cut back to the part you weren't tracked on, on any project.
	if code, body := post(claim, builder, packet(day+4900, day+5100)); code != 303 {
		t.Fatalf("a run overlapping Radio work: %d %s", code, body)
	}
	var kept string
	if err := a.db.QueryRow(ctx, `SELECT string_agg(start_s-$2 || '-' || end_s-$2, ' ') FROM submitted_runs WHERE submission=$1`, id, day).Scan(&kept); err != nil || kept != "4900-5000" {
		t.Fatalf("cut run %q %v", kept, err)
	}
	if code, _ := post(claim, reviewer, packet(day+3000, day+3600)); code != 404 {
		t.Fatalf("someone else added runs: %d", code)
	}
	if code, body := post(claim, builder, packet(day+3000, day+3600)); code != 303 {
		t.Fatalf("add runs: %d %s", code, body)
	}
	if code, _ := post(claim, builder, url.Values{"action": {"grant"}, "consent": {"yes"}, "revision": {"1"}}); code != 303 {
		t.Fatalf("stale consent: %d", code)
	}
	if strings.Contains(page("/submissions", reviewer), "Bento Engine") {
		t.Fatal("consent given before the runs were added still applied")
	}
	if code, body := post(claim, builder, url.Values{"action": {"grant"}, "consent": {"yes"}, "revision": {"2"}}); code != 303 {
		t.Fatalf("grant: %d %s", code, body)
	}
	if body := page(claim, reviewer); !strings.Contains(body, "Unattended runs the builder included") || !strings.Contains(body, `name="type-R1"`) ||
		!strings.Contains(body, "human-led 100%, AI-directed 50%, eligible unattended execution 10%") {
		t.Fatal("reviewer form is missing work types or runs")
	}
	if code, _ := post(claim, builder, packet(day+3000, day+3600)); code != 404 {
		t.Fatalf("runs changed after consent: %d", code)
	}
	decision := url.Values{"action": {"decide"}, "reason": {"Matches the design notes"}, "type-R1": {"unattended"}, "outcome-R1": {"Kept the cache fix it produced"}}
	for position := 1; position <= 10; position++ {
		kind := "human"
		if position > 6 {
			kind = "directed"
		}
		decision.Set("type-L"+strconv.Itoa(position), kind)
	}
	if code, body := post(claim, reviewer, decision); code != 303 {
		t.Fatalf("decide: %d %s", code, body)
	}
	if body := page(claim, builder); !strings.Contains(body, "· 30m · Human-led") || !strings.Contains(body, "· 20m · AI-directed") {
		t.Fatal("neighbouring windows weren't joined in the decision")
	}
	for _, want := range []string{"<dt>Approved human time</dt><dd>50m</dd>", "<dt>Approved unattended runtime</dt><dd>10m (60 s of credit)</dd>",
		"<dt>Program credit</dt><dd>41m</dd>", "3000 seconds approved", "Project result: Kept the cache fix it produced"} {
		if !strings.Contains(page(claim, builder), want) {
			t.Fatalf("decision page lacks %q", want)
		}
	}
	// A second device now reports Radio work during the second half of the awarded run: one award per instant.
	secondDevice := secret()
	if err := a.addDevice(ctx, owner, "Desktop", secondDevice); err != nil {
		t.Fatal(err)
	}
	if err := a.saveDays(ctx, secondDevice, []syncDay{{Day: day, Revision: 1, Intervals: []span{
		{StartS: day + 3300, EndS: day + 3600, Project: radio, Human: true}}}}); err != nil {
		t.Fatal(err)
	}
	other := freeze(radio)
	if code, body := post(other, builder, url.Values{"action": {"grant"}, "consent": {"yes"}, "revision": {"0"}}); code != 303 {
		t.Fatalf("grant radio: %d %s", code, body)
	}
	// Radio's ledger holds the 3300-3600 stretch first, then the later 5000-5600 work in five-minute pieces.
	radioDecision := url.Values{"action": {"decide"}, "reason": {"Radio work"}, "type-L1": {"human"}}
	if code, _ := post(other, reviewer, radioDecision); code != 409 {
		t.Fatalf("awarded the same instant twice: %d", code)
	}
	// An appeal replaces the award under the original policy, and the first decision stays on record.
	if code, body := post(claim, builder, url.Values{"action": {"appeal"}, "reason": {"Check the last range"}}); code != 303 {
		t.Fatalf("appeal: %d %s", code, body)
	}
	if code, body := post(claim, builder, url.Values{"action": {"share-appeal"}, "reviewer": {"second-reviewer"}, "consent": {"yes"}, "appeal-revision": {"0"}}); code != 303 {
		t.Fatalf("share appeal: %d %s", code, body)
	}
	appeal := url.Values{}
	for name, values := range decision {
		appeal[name] = values
	}
	appeal.Set("action", "decide-appeal")
	appeal.Set("appeal-revision", "1")
	appeal.Del("type-L10")
	appeal.Set("split-L10", "2m directed; 3m idle")
	appeal.Del("type-R1")
	appeal.Del("outcome-R1")
	appeal.Set("split-R1", "5m unattended; 5m idle")
	appeal.Set("outcome-R1", "Kept the cache fix it produced")
	if code, body := post(claim, second, appeal); code != 303 {
		t.Fatalf("decide appeal: %d %s", code, body)
	}
	// 30 + 0.5 × 17 + 0.1 × 5 minutes = 39 min
	if body := page(claim, builder); !strings.Contains(body, "<dt>Program credit</dt><dd>39m</dd>") {
		t.Fatalf("appeal credit: %s", body)
	}
	if body := page(claim, reviewer); !strings.Contains(body, "<dt>Program credit</dt><dd>41m</dd>") {
		t.Fatal("the first reviewer saw the appeal decision")
	}
	// The appeal freed the second half of the run, so Radio's time there can now be approved.
	if code, body := post(other, reviewer, radioDecision); code != 303 {
		t.Fatalf("radio after appeal: %d %s", code, body)
	}
	var rounds string
	if err := a.db.QueryRow(ctx, `SELECT string_agg(DISTINCT round::text, ',') FROM award_segments WHERE submission=$1`, id).Scan(&rounds); err != nil || rounds != "1,2" {
		t.Fatalf("rounds %q %v", rounds, err)
	}
}

// Decisions made before work types move into award_segments once, as human-led, and keep their meaning.
func TestEarlierDecisionsMoveOnce(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	if _, err := a.db.Exec(ctx, `
		INSERT INTO members (handle) VALUES ('old-builder');
		INSERT INTO projects (member_id,label) SELECT id,'Old' FROM members WHERE handle='old-builder';
		INSERT INTO submissions (owner,project,start_s,end_s,project_label,commit_url,decision_at,appeal_reason,appeal_decided_at,initial_award_positions)
			SELECT member_id,id,0,900,'Old','',now(),'why',now(),ARRAY[1,2] FROM projects;
		INSERT INTO submitted_ranges (submission,position,start_s,end_s,human_supported,sample)
			SELECT s.id,n,(n-1)*300,n*300,true,'' FROM submissions s, generate_series(1,3) n;
		INSERT INTO awards (submission,position,owner,start_s,end_s)
			SELECT s.id,3,s.owner,600,900 FROM submissions s`); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := migrate(ctx, a.db); err != nil {
			t.Fatal(err)
		}
	}
	var moved string
	if err := a.db.QueryRow(ctx, `SELECT string_agg(round || ':' || start_s || '-' || end_s || ':' || work_type, ' ' ORDER BY round, start_s),
		(SELECT count(*) FROM awards)::text FROM award_segments`).Scan(&moved, new(string)); err != nil {
		t.Fatal(err)
	}
	if moved != "1:0-300:human 1:300-600:human 2:600-900:human" {
		t.Fatalf("moved %q", moved)
	}
	var policy int
	if err := a.db.QueryRow(ctx, `SELECT policy_version FROM submissions`).Scan(&policy); err != nil || policy != 0 {
		t.Fatalf("an earlier claim changed policy: %d %v", policy, err)
	}
}
