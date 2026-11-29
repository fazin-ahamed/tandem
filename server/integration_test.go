// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

func testApplication(t *testing.T) *application {
	t.Helper()
	connection := os.Getenv("TANDEM_TEST_DATABASE_URL")
	if connection == "" {
		t.Skip("set TANDEM_TEST_DATABASE_URL for a disposable PostgreSQL integration test")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, connection)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(admin.Close)
	name := fmt.Sprintf("tandem_test_%d", time.Now().UnixNano())
	if _, err := admin.Exec(ctx, "CREATE SCHEMA "+name); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _, _ = admin.Exec(ctx, "DROP SCHEMA "+name+" CASCADE") })
	config, err := pgxpool.ParseConfig(connection)
	if err != nil {
		t.Fatal(err)
	}
	config.ConnConfig.RuntimeParams["search_path"] = name
	db, err := pgxpool.NewWithConfig(ctx, config)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(db.Close)
	if err := migrate(ctx, db); err != nil {
		t.Fatal(err)
	}
	app := &application{db: db, origin: "https://tandem.test", host: "tandem.test", secure: true, page: []byte(`<html lang="en">`)}
	if err := app.bindDeletionJournal(ctx, privateTestDir(t), false); err != nil {
		t.Fatal(err)
	}
	return app
}

func privateTestDir(t *testing.T) string {
	t.Helper()
	dir := filepath.Join(t.TempDir(), "journal")
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	return dir
}

func testRequest(a *application, method, path, contentType, body, origin, auth string, session *http.Cookie) *httptest.ResponseRecorder {
	request := httptest.NewRequest(method, a.origin+path, strings.NewReader(body))
	if origin != "" {
		request.Header.Set("Origin", origin)
	}
	if contentType != "" {
		request.Header.Set("Content-Type", contentType)
	}
	if auth != "" {
		request.Header.Set("Authorization", "Bearer "+auth)
	}
	if session != nil {
		request.AddCookie(session)
	}
	response := httptest.NewRecorder()
	a.routes().ServeHTTP(response, request)
	return response
}

func testLogin(t *testing.T, a *application, handle string) *http.Cookie {
	t.Helper()
	code, err := invite(context.Background(), a.db, handle)
	if err != nil {
		t.Fatal(err)
	}
	post := func(origin string) *httptest.ResponseRecorder {
		return testRequest(a, "POST", "/login", "application/x-www-form-urlencoded", "code="+code, origin, "", nil)
	}
	if response := post("https://untrusted.test"); response.Code != 403 {
		t.Fatalf("cross-origin login: %d", response.Code)
	}
	response := post(a.origin)
	if response.Code != 303 {
		t.Fatalf("login: %d %s", response.Code, response.Body.String())
	}
	cookies := response.Result().Cookies()
	if len(cookies) != 1 || !cookies[0].Secure || !cookies[0].HttpOnly || cookies[0].SameSite != http.SameSiteStrictMode {
		t.Fatalf("invalid browser session cookie")
	}
	if response := post(a.origin); response.Code != 401 {
		t.Fatalf("login code was reusable: %d", response.Code)
	}
	return cookies[0]
}

func TestAccountSyncAndPrivateDashboard(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	primary := testLogin(t, a, "north-star")
	other := testLogin(t, a, "other-user")
	postSettings := func(session *http.Cookie, values url.Values) *httptest.ResponseRecorder {
		return testRequest(a, "POST", "/settings", "application/x-www-form-urlencoded", values.Encode(), a.origin, "", session)
	}
	if response := postSettings(primary, url.Values{"action": {"project"}, "label": {"Radio <private>"},
		"repository": {"https://github.com/example/radio"}}); response.Code != 303 {
		t.Fatal(response.Code, response.Body.String())
	}
	if response := postSettings(other, url.Values{"action": {"project"}, "label": {"Other"}}); response.Code != 303 {
		t.Fatal(response.Code)
	}
	if response := testRequest(a, "GET", "/settings", "", "", "", "", primary); response.Code != 200 ||
		!strings.Contains(response.Body.String(), "Radio &lt;private&gt;") {
		t.Fatal("settings did not escape project names")
	}
	var mainID, foreignID string
	var memberID int64
	if err := a.db.QueryRow(ctx, `SELECT p.id,p.member_id FROM projects p WHERE p.label='Radio <private>'`).Scan(&mainID, &memberID); err != nil {
		t.Fatal(err)
	}
	if err := a.db.QueryRow(ctx, `SELECT id FROM projects WHERE label='Other'`).Scan(&foreignID); err != nil {
		t.Fatal(err)
	}
	token := secret()
	if err := a.addDevice(ctx, memberID, "Laptop", token); err != nil {
		t.Fatal(err)
	}
	var deviceID int64
	if err := a.db.QueryRow(ctx, `SELECT id FROM devices WHERE digest=$1`, digest(token)).Scan(&deviceID); err != nil {
		t.Fatal(err)
	}

	now := time.Now().Unix()
	day := utcDay(now - daySeconds)
	send := func(revision int64, intervals []span) *httptest.ResponseRecorder {
		body, err := json.Marshal(map[string][]syncDay{"days": {{Day: day, Revision: revision, Intervals: intervals}}})
		if err != nil {
			t.Fatal(err)
		}
		return testRequest(a, "POST", "/v1/sync", "application/json", string(body), "", token, nil)
	}
	segment := []span{{StartS: day + 10, EndS: day + 310, Project: mainID, Human: true}}
	for range 2 {
		if response := send(1, segment); response.Code != 204 {
			t.Fatalf("sync: %d %s", response.Code, response.Body.String())
		}
	}
	if response := send(1, nil); response.Code != 409 {
		t.Fatalf("changed retry: %d", response.Code)
	}
	if response := send(2, []span{{StartS: day + 10, EndS: day + 20, Project: foreignID}}); response.Code != 400 {
		t.Fatalf("cross-account sync: %d", response.Code)
	}

	var bounds []string
	for i := 0; i < 8; i++ {
		bounds = append(bounds, fmt.Sprint((day+int64(i)*daySeconds)*1000))
	}
	path := "/v1/dashboard/week?bounds=" + strings.Join(bounds, ",")
	private := testRequest(a, "GET", path, "", "", "", "", primary)
	if private.Code != 200 || !strings.Contains(private.Body.String(), `[300000,0,0,0,0,0,0]`) {
		t.Fatal(private.Code, private.Body.String())
	}
	if stranger := testRequest(a, "GET", path, "", "", "", "", other); stranger.Code != 200 || stranger.Body.String() != "{\"projects\":[]}\n" {
		t.Fatal(stranger.Code, stranger.Body.String())
	}
	if anon := testRequest(a, "GET", path, "", "", "", "", nil); anon.Code != 401 {
		t.Fatal(anon.Code)
	}
	profile := testRequest(a, "GET", "/p/north-star", "", "", "", "", nil)
	if profile.Code != 200 || strings.Contains(profile.Body.String(), "private&gt;") {
		t.Fatal("public profile leaked private data")
	}
	postSettings(primary, url.Values{"action": {"visibility"}})
	if hidden := testRequest(a, "GET", "/p/north-star", "", "", "", "", nil); hidden.Code != 404 {
		t.Fatal(hidden.Code)
	}
	postSettings(primary, url.Values{"action": {"revoke"}, "device": {fmt.Sprint(deviceID)}})
	if response := send(2, nil); response.Code != 401 {
		t.Fatal("revoked credential accepted")
	}
}

func TestDashboardPairingCodesScopeAndRetry(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	builder := testLogin(t, a, "pair-builder")
	_ = testLogin(t, a, "other-builder")
	var scoped, extra, foreign string
	for _, row := range []struct {
		label, owner string
		id           *string
	}{{"Radio", "pair-builder", &scoped}, {"Extra", "pair-builder", &extra}, {"Hidden", "other-builder", &foreign}} {
		if err := a.db.QueryRow(ctx, `INSERT INTO projects (member_id,label)
			SELECT id,$1 FROM members WHERE handle=$2 RETURNING id`, row.label, row.owner).Scan(row.id); err != nil {
			t.Fatal(err)
		}
	}
	if got := testRequest(a, "POST", "/settings", "application/x-www-form-urlencoded",
		"action=pair-code&label=Fixture", "https://untrusted.test", "", builder).Code; got != 403 {
		t.Fatalf("cross-origin code issuance: %d", got)
	}
	issue := func() string {
		t.Helper()
		response := testRequest(a, "POST", "/settings", "application/x-www-form-urlencoded",
			"action=pair-code&label=Fixture", a.origin, "", builder)
		_, ticket, found := strings.Cut(response.Body.String(), `value="`+a.origin+" ")
		code, _, _ := strings.Cut(ticket, `"`)
		if response.Code != 200 || !found || !secretPattern.MatchString(code) {
			t.Fatalf("could not issue pairing code: %d", response.Code)
		}
		return code
	}
	preview := func(code string) *httptest.ResponseRecorder {
		return testRequest(a, "GET", "/v1/pairing", "", "", "", code, nil)
	}
	code := issue()
	expired := code
	code = issue()
	if preview(expired).Code != 401 || preview("").Code != 401 {
		t.Fatal("pairing accepted a replaced or absent code")
	}
	before := preview(code)
	if before.Code != 200 || !strings.Contains(before.Body.String(), scoped) || strings.Contains(before.Body.String(), foreign) {
		t.Fatal("pairing preview returned an incorrect project list")
	}
	var count int
	if err := a.db.QueryRow(ctx, `SELECT count(*) FROM devices`).Scan(&count); err != nil || count != 0 {
		t.Fatalf("preview registered a device: %d %v", count, err)
	}
	redeem := func(key string, projects ...string) int {
		body, err := json.Marshal(map[string]any{"device_digest": fmt.Sprintf("%x", digest(key)), "projects": projects})
		if err != nil {
			t.Fatal(err)
		}
		return testRequest(a, "POST", "/v1/pairing", "application/json", string(body), "", code, nil).Code
	}
	deviceKey := secret()
	if redeem(deviceKey, foreign) != 400 || redeem(deviceKey, scoped) != 204 || redeem(deviceKey, scoped) != 204 ||
		redeem(deviceKey, extra) != 401 || redeem(secret(), scoped) != 401 || preview(code).Code != 401 {
		t.Fatal("pairing did not honor ownership, scope, or retry rules")
	}
	day := utcDay(time.Now().Unix() - daySeconds)
	send := func(project string) int {
		body, err := json.Marshal(map[string][]syncDay{"days": {{Day: day, Revision: 1,
			Intervals: []span{{StartS: day + 10, EndS: day + 310, Project: project}}}}})
		if err != nil {
			t.Fatal(err)
		}
		return testRequest(a, "POST", "/v1/sync", "application/json", string(body), "", deviceKey, nil).Code
	}
	if send(extra) != 400 || send(scoped) != 204 {
		t.Fatal("sync accepted an unselected project or rejected a selected project")
	}
	if err := a.db.QueryRow(ctx, `SELECT count(*) FROM devices`).Scan(&count); err != nil || count != 1 {
		t.Fatalf("retry created another device: %d %v", count, err)
	}
	if _, err := a.db.Exec(ctx, `UPDATE devices SET revoked_at=now() WHERE digest=$1`, digest(deviceKey)); err != nil {
		t.Fatal(err)
	}
	if send(scoped) != 401 || redeem(deviceKey, scoped) != 401 {
		t.Fatal("revoked device regained access")
	}
	code = issue()
	if _, err := a.db.Exec(ctx, `UPDATE pairing_codes SET expires_at=now() WHERE digest=$1`, digest(code)); err != nil {
		t.Fatal(err)
	}
	if preview(code).Code != 401 || redeem(secret(), scoped) != 401 {
		t.Fatal("expired pairing code remained usable")
	}
}

func TestWeekDeduplication(t *testing.T) {
	projects := map[string]*dailyProject{"a": {Label: "A"}, "b": {Label: "B"}}
	bounds := [8]int64{0, 100, 200, 300, 400, 500, 600, 700}
	result := weekTotals(projects, []span{
		{StartS: 80, EndS: 160, Project: "a"}, {StartS: 90, EndS: 160, Project: "a", Human: true},
		{StartS: 120, EndS: 140, Project: "b"},
	}, bounds)
	if result[0].Tracked != [7]int64{20_000, 40_000} || result[0].Human != [7]int64{10_000, 40_000} ||
		result[1].Tracked != [7]int64{} {
		t.Fatalf("incorrect aggregate: %#v %#v", result[0], result[1])
	}
}

func TestFrozenReviewScopeAndConcurrentAwards(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	builder := testLogin(t, a, "radio-builder")
	reviewer := testLogin(t, a, "radio-reviewer")
	other := testLogin(t, a, "unrelated-reviewer")
	var ownerID, reviewerID int64
	if err := a.db.QueryRow(ctx, `SELECT id FROM members WHERE handle='radio-builder'`).Scan(&ownerID); err != nil {
		t.Fatal(err)
	}
	if err := a.db.QueryRow(ctx, `SELECT id FROM members WHERE handle='radio-reviewer'`).Scan(&reviewerID); err != nil {
		t.Fatal(err)
	}
	if _, err := a.db.Exec(ctx, `INSERT INTO reviewers (member_id) SELECT id FROM members WHERE handle LIKE '%reviewer'`); err != nil {
		t.Fatal(err)
	}
	var projectID string
	repository := "https://github.com/example/radio"
	if err := a.db.QueryRow(ctx, `INSERT INTO projects(member_id,label,repository) VALUES ($1,'Radio',$2) RETURNING id`, ownerID, repository).Scan(&projectID); err != nil {
		t.Fatal(err)
	}
	token := secret()
	if err := a.addDevice(ctx, ownerID, "Laptop", token); err != nil {
		t.Fatal(err)
	}
	now := time.Now().Unix()
	day := utcDay(now - 2*daySeconds)
	batch := []syncDay{{Day: day, Revision: 1, Intervals: []span{{StartS: day + 10, EndS: day + 1511, Project: projectID}}}}
	if err := a.saveDays(ctx, token, batch); err != nil {
		t.Fatal(err)
	}
	date := func(s int64) string { return time.Unix(s, 0).UTC().Format(time.DateOnly) }
	startAndEnd := func(start, end int64) string {
		return (url.Values{"project": {projectID}, "reviewer": {"radio-reviewer"}, "start": {date(start)}, "end": {date(end)},
			"commit": {repository + "/commit/" + strings.Repeat("a", 40)}}).Encode()
	}
	post := func(path string, session *http.Cookie, form string) *httptest.ResponseRecorder {
		return testRequest(a, "POST", path, "application/x-www-form-urlencoded", form, a.origin, "", session)
	}
	get := func(path string, session *http.Cookie) *httptest.ResponseRecorder {
		return testRequest(a, "GET", path, "", "", "", "", session)
	}
	first := post("/submissions", builder, startAndEnd(day, day+daySeconds))
	duplicateRange := post("/submissions", builder, startAndEnd(day-daySeconds, day+daySeconds))
	if first.Code != 303 || duplicateRange.Code != 303 {
		t.Fatalf("freeze %d %s, %d %s", first.Code, first.Body, duplicateRange.Code, duplicateRange.Body)
	}
	path := first.Header().Get("Location")
	second := duplicateRange.Header().Get("Location")
	if path == second {
		t.Fatal("distinct ranges reused a claim")
	}
	if _, err := a.db.Exec(ctx, `UPDATE submissions SET sample_policy=1,sample_draws=NULL WHERE id=$1`, strings.TrimPrefix(second, "/submissions/")); err != nil {
		t.Fatal(err)
	}
	before := get(path, builder)
	if before.Code != 200 || strings.Count(before.Body.String(), "random sample") != 2 || strings.Count(before.Body.String(), "lower coverage sample") != 2 {
		t.Fatalf("frozen preview samples: %d %s", before.Code, before.Body)
	}
	if !strings.Contains(before.Body.String(), "draws from submitted seconds") || !strings.Contains(before.Body.String(), "Other ranges (2)") ||
		!strings.Contains(before.Body.String(), date(day)+" to "+date(day+daySeconds)) ||
		!strings.Contains(get(second, builder).Body.String(), "draws from submitted ranges") ||
		!strings.Contains(get(second, builder).Body.String(), "Draw offsets are unavailable") {
		t.Fatal("sample method and unsampled ranges must be visible in the preview")
	}
	var draws []int64
	id := strings.TrimPrefix(path, "/submissions/")
	if err := a.db.QueryRow(ctx, `SELECT sample_draws FROM submissions WHERE id=$1`, id).Scan(&draws); err != nil || len(draws) != 2 {
		t.Fatalf("missing recorded sample draws: %v, %v", draws, err)
	}
	offsets := make([]string, 0, len(draws))
	for _, draw := range draws {
		displayed := fmt.Sprintf("Recorded second offset <code>%d</code>", draw)
		if !strings.Contains(before.Body.String(), displayed) {
			t.Fatalf("sample draw %d missing from builder preview", draw)
		}
		offsets = append(offsets, displayed)
	}
	rows, err := a.db.Query(ctx, `SELECT position,end_s-start_s,sample FROM submitted_ranges WHERE submission=$1 ORDER BY position`, id)
	if err != nil {
		t.Fatal(err)
	}
	type auditRange struct {
		Position int
		Seconds  int64
		Sample   string
	}
	ranges, err := pgx.CollectRows(rows, pgx.RowToStructByPos[auditRange])
	if err != nil {
		t.Fatal(err)
	}
	picked := make(map[int]bool)
	var randomSeconds, lowerCoverageSeconds int64
	for _, offset := range draws {
		found := false
		for _, part := range ranges {
			if picked[part.Position] {
				continue
			}
			if offset < part.Seconds {
				if part.Sample != "random" {
					t.Fatalf("recorded offset selected unexpected range %+v", part)
				}
				picked[part.Position], found = true, true
				randomSeconds += part.Seconds
				break
			}
			offset -= part.Seconds
		}
		if !found {
			t.Fatal("recorded offset exceeded remaining ledger")
		}
	}
	for _, part := range ranges {
		if part.Sample == "lower coverage" {
			lowerCoverageSeconds += part.Seconds
		}
	}
	for _, metric := range []string{
		"Editor support reported</dt><dd>0s</dd>",
		"Random sample</dt><dd>" + duration(randomSeconds) + "</dd>",
		"Lower-coverage sample</dt><dd>" + duration(lowerCoverageSeconds) + "</dd>",
	} {
		if !strings.Contains(before.Body.String(), metric) {
			t.Fatalf("incorrect coverage summary: %q", metric)
		}
	}
	if get(path, reviewer).Code != 404 || post(path, reviewer, "action=decide&reason=too+early").Code != 404 {
		t.Fatal("reviewer accessed an unshared claim")
	}
	const gitDate = "2026-01-02T03:04:05Z"
	githubCalls := 0
	a.githubTransport = githubTestTransport(func(r *http.Request) (*http.Response, error) {
		githubCalls++
		if r.URL.String() != "https://api.github.com/repos/example/radio/git/commits/"+strings.Repeat("a", 40) {
			t.Fatal("GitHub received an unexpected request")
		}
		if githubCalls == 1 {
			return &http.Response{StatusCode: 429, Body: io.NopCloser(strings.NewReader(""))}, nil
		}
		reply := fmt.Sprintf(`{"sha":%q,"committer":{"date":%q,"email":"private-marker"},"message":"private-marker"}`, strings.Repeat("a", 40), gitDate)
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(reply))}, nil
	})
	check := func(claim string, user *http.Cookie) *httptest.ResponseRecorder {
		return post(claim, user, "action=check-commit")
	}
	if check(path, reviewer).Code != 404 || check(path, other).Code != 404 || githubCalls != 0 {
		t.Fatal("a reviewer could trigger the external lookup")
	}
	unavailable := check(second, builder)
	if unavailable.Code != 303 || !strings.HasSuffix(unavailable.Header().Get("Location"), "?commit-check=unavailable") ||
		!strings.Contains(get(unavailable.Header().Get("Location"), builder).Body.String(), "limited the check") {
		t.Fatal("GitHub failure blocked the draft or lacked feedback")
	}
	if check(path, builder).Code != 303 || check(path, builder).Code != 303 || githubCalls != 2 {
		t.Fatal("the successful check did not persist or prevent repeated requests")
	}
	preview := get(path, builder).Body.String()
	if !strings.Contains(preview, "Public commit checked") || !strings.Contains(preview, "Jan 02, 2026 03:04 UTC") ||
		strings.Contains(preview, "private-marker") || get(path, reviewer).Code != 404 {
		t.Fatal("the draft commit check was inaccurate or disclosed extra metadata")
	}
	if post(path, builder, "action=grant").Code != 400 {
		t.Fatal("missing explicit consent")
	}
	manifestResponse := get(path+"/evidence", builder)
	if manifestResponse.Code != 200 || get(path+"/evidence", reviewer).Code != 404 {
		t.Fatal("manifest was not restricted to the builder's unshared claim")
	}
	var manifest struct {
		Version    int
		Submission string
		Windows    []evidenceWindow
	}
	if err := json.Unmarshal(manifestResponse.Body.Bytes(), &manifest); err != nil || manifest.Version != 2 || len(manifest.Windows) != 4 {
		t.Fatal("invalid challenge", err)
	}
	if legacy := get(path+"/evidence?version=1", builder); legacy.Code != 200 ||
		!strings.Contains(legacy.Body.String(), `"version":1`) {
		t.Fatal("missing legacy request")
	}
	legacyID := strings.TrimPrefix(second, "/submissions/")
	var legacyPosition int
	if err := a.db.QueryRow(ctx, `SELECT min(position) FROM submitted_ranges WHERE submission=$1 AND sample<>''`, legacyID).
		Scan(&legacyPosition); err != nil {
		t.Fatal(err)
	}
	legacyPacket := fmt.Sprintf(`{"version":1,"submission":%q,"samples":[{"position":%d,"editor":9}]}`, legacyID, legacyPosition)
	if response := post(second, builder, (url.Values{"action": {"attach"}, "packet": {legacyPacket}}).Encode()); response.Code != 303 {
		t.Fatal("legacy packet rejected:", response.Code)
	}
	evidence := func(position int, seconds int64) string {
		body, err := json.Marshal(evidencePacket{Version: 2, Submission: manifest.Submission,
			Samples: []evidenceCounts{{Position: position, Editor: 16, Interactions: 2,
				Seconds: &evidenceSeconds{SupportedWithAgent: seconds, AgentWithoutCountedTime: 1}}}})
		if err != nil {
			t.Fatal(err)
		}
		return (url.Values{"action": {"attach"}, "packet": {string(body)}}).Encode()
	}
	firstSample := manifest.Windows[0]
	for _, window := range manifest.Windows {
		if window.EndS-window.StartS > firstSample.EndS-firstSample.StartS {
			firstSample = window
		}
	}
	if post(path, builder, evidence(12, 1)).Code != 400 || post(path, reviewer, evidence(firstSample.Position, 1)).Code != 404 ||
		post(path, builder, evidence(firstSample.Position, firstSample.EndS-firstSample.StartS)).Code != 400 {
		t.Fatal("out-of-scope evidence was accepted")
	}
	if response := post(path, builder, evidence(firstSample.Position, 1)); response.Code != 303 {
		t.Fatal("attach evidence:", response.Code, response.Body)
	}
	if !strings.Contains(get(path, builder).Body.String(), "1 s during an observed agent run.") || get(path, reviewer).Code != 404 {
		t.Fatal("evidence must preview privately before consent")
	}
	obsolete := post(path, builder, "action=grant&consent=yes&revision=0")
	next := obsolete.Header().Get("Location")
	if obsolete.Code != 303 || !strings.HasSuffix(next, "?evidence-changed=1") || get(path, reviewer).Code != 404 ||
		!strings.Contains(get(next, builder).Body.String(), "Evidence changed since your last preview") {
		t.Fatal("a stale preview shared revised evidence")
	}
	const disclose = "action=ai-use&ai-use=outside"
	if post(path, reviewer, disclose).Code != 404 || post(path, builder, "action=ai-use&ai-use=invalid").Code != 400 ||
		post(path, builder, disclose).Code != 303 || post(path, builder, disclose).Code != 303 {
		t.Fatal("AI disclosure must be optional, scoped and idempotent")
	}
	consent := post(path, builder, "action=grant&consent=yes&revision=2")
	if !strings.HasSuffix(consent.Header().Get("Location"), "?evidence-changed=1") || get(path, reviewer).Code != 404 ||
		!strings.Contains(get(path, builder).Body.String(), "Builder reports using AI that Tandem may have missed.") {
		t.Fatal("the changed AI disclosure did not require a fresh preview")
	}
	const noteText = "I read the protocol spec <draft> while the agent was idle."
	buildNote := func(note string) string {
		return (url.Values{"action": {"builder-note"}, "note": {note}}).Encode()
	}
	note := buildNote(noteText)
	if post(path, reviewer, note).Code != 404 ||
		post(path, builder, buildNote(strings.Repeat("é", 1001))).Code != 400 ||
		post(path, builder, buildNote("invalid\x00note")).Code != 400 ||
		post(path, builder, note+"&note=duplicate").Code != 400 ||
		post(path, builder, note).Code != 303 || post(path, builder, note).Code != 303 {
		t.Fatal("builder note validation or access failed")
	}
	notePreview := get(path, builder).Body.String()
	const escapedNote = "I read the protocol spec &lt;draft&gt; while the agent was idle."
	if !strings.Contains(notePreview, escapedNote) || strings.Contains(notePreview, noteText) || get(path, reviewer).Code != 404 {
		t.Fatal("the note did not preview safely before consent")
	}
	if post(path, builder, buildNote("  ")).Code != 303 || strings.Contains(get(path, builder).Body.String(), escapedNote) ||
		post(path, builder, note).Code != 303 {
		t.Fatal("the builder could not clear and re-add the note")
	}
	consent = post(path, builder, "action=grant&consent=yes&revision=3")
	if !strings.HasSuffix(consent.Header().Get("Location"), "?evidence-changed=1") || get(path, reviewer).Code != 404 {
		t.Fatal("an old consent preview shared the changed builder note")
	}
	for _, claim := range []struct {
		path     string
		revision string
	}{{path, "6"}, {second, "1"}} {
		if response := post(claim.path, builder, "action=grant&consent=yes&revision="+claim.revision); response.Code != 303 ||
			response.Header().Get("Location") != claim.path {
			t.Fatalf("grant: %d %s", response.Code, response.Body)
		}
	}
	if get(path, reviewer).Code != 200 || get(path, other).Code != 404 {
		t.Fatal("reviewer scope ignored")
	}
	if !strings.Contains(get(path, reviewer).Body.String(), "Public commit checked") ||
		!strings.Contains(get(second, reviewer).Body.String(), "Builder-supplied link for manual review") ||
		check(second, builder).Code != 404 || githubCalls != 2 {
		t.Fatal("shared commit evidence changed or displayed the wrong scope")
	}
	reviewerEvidence := get(path, reviewer).Body.String()
	if !strings.Contains(reviewerEvidence, "Builder attached 16 editor heartbeats") ||
		!strings.Contains(reviewerEvidence, "Agent running without counted time on this project 1 s.") ||
		!strings.Contains(reviewerEvidence, fmt.Sprintf("Unclassified by this recorder %d s.", firstSample.EndS-firstSample.StartS-2)) ||
		!strings.Contains(get(second, reviewer).Body.String(), "Builder attached 9 editor heartbeats") ||
		strings.Contains(get(second, reviewer).Body.String(), "Time on the builder’s recorder") ||
		!strings.Contains(reviewerEvidence, "Counts are self-reported.") ||
		!strings.Contains(reviewerEvidence, "Evidence counts unavailable for this window.") ||
		!strings.Contains(reviewerEvidence, "Builder reports using AI that Tandem may have missed.") ||
		!strings.Contains(reviewerEvidence, escapedNote) ||
		strings.Contains(reviewerEvidence, "Edit note") ||
		!strings.Contains(get(second, reviewer).Body.String(), "No AI disclosure provided.") ||
		post(path, builder, "action=ai-use&ai-use=none").Code != 404 ||
		post(path, builder, buildNote("")).Code != 404 ||
		post(path, builder, evidence(manifest.Windows[1].Position, 1)).Code != 404 || get(path+"/evidence", builder).Code != 404 {
		t.Fatal("evidence scope changed after consent")
	}
	if response := post(path, reviewer, "action=decide&reason=test&position=599"); response.Code != 400 {
		t.Fatal("an out-of-scope range was accepted", response.Code)
	}
	batch[0].Revision = 2
	batch[0].Intervals = nil
	if err := a.saveDays(ctx, token, batch); err != nil {
		t.Fatal(err)
	}
	retry := post("/submissions", builder, startAndEnd(day, day+daySeconds))
	reviewed := get(path, reviewer)
	if retry.Header().Get("Location") != path || reviewed.Code != 200 || !strings.Contains(reviewed.Body.String(), "1501 seconds submitted") {
		t.Fatal("later sync altered the frozen claim")
	}
	for _, offset := range offsets {
		if !strings.Contains(reviewed.Body.String(), offset) {
			t.Fatal("the reviewer did not receive the original sample draw")
		}
	}

	results := make(chan int, 2)
	for _, claim := range []string{path, second} {
		go func() { results <- post(claim, reviewer, "action=decide&reason=Reviewed&position=1").Code }()
	}
	one, two := <-results, <-results
	if min(one, two) != 303 || max(one, two) != 409 {
		t.Fatalf("concurrent credit: %d and %d", one, two)
	}
	var approved int
	if err := a.db.QueryRow(ctx, `SELECT coalesce(sum(end_s-start_s),0) FROM award_segments WHERE owner=$1`, ownerID).Scan(&approved); err != nil || approved != 300 {
		t.Fatalf("award ledger has %d seconds; %v", approved, err)
	}
	if post(path, builder, "action=withdraw").Code != 303 || get(path, reviewer).Code != 404 {
		t.Fatal("withdrawal left access active")
	}
	if _, err := a.db.Exec(ctx, `UPDATE submissions SET grant_expires=now()-interval '1 minute' WHERE id=$1`, strings.TrimPrefix(second, "/submissions/")); err != nil {
		t.Fatal(err)
	}
	if get(second, reviewer).Code != 404 {
		t.Fatal("expired grant retained access")
	}
	if post("/settings", builder, "action=delete&confirm=radio-builder").Code != 303 || get(path, reviewer).Code != 404 {
		t.Fatal("account deletion left a claim visible")
	}
	var left int
	if err := a.db.QueryRow(ctx, `SELECT (SELECT count(*) FROM submissions WHERE owner=$1)+(SELECT count(*) FROM award_segments WHERE owner=$1)`, ownerID).Scan(&left); err != nil || left != 0 {
		t.Fatal("account deletion left submitted or approved time", left, err)
	}
}

func TestIndependentAppealConsentAndAwards(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	builder := testLogin(t, a, "builder")
	first := testLogin(t, a, "first-reviewer")
	second := testLogin(t, a, "appeal-reviewer")
	outsider := testLogin(t, a, "outsider")
	if _, err := a.db.Exec(ctx, `INSERT INTO reviewers (member_id) SELECT id FROM members WHERE handle LIKE '%-reviewer';
		INSERT INTO projects (member_id,label) SELECT id,'Radio' FROM members WHERE handle='builder'`); err != nil {
		t.Fatal(err)
	}
	var projectID string
	var ownerID int64
	if err := a.db.QueryRow(ctx, `SELECT id::text,member_id FROM projects WHERE label='Radio'`).Scan(&projectID, &ownerID); err != nil {
		t.Fatal(err)
	}
	var firstID int64
	if err := a.db.QueryRow(ctx, `SELECT id FROM members WHERE handle='first-reviewer'`).Scan(&firstID); err != nil {
		t.Fatal(err)
	}
	token := secret()
	if err := a.addDevice(ctx, ownerID, "Laptop", token); err != nil {
		t.Fatal(err)
	}
	now := time.Now().Unix()
	day := utcDay(now - 2*daySeconds)
	if err := a.saveDays(ctx, token, []syncDay{{Day: day, Revision: 1,
		Intervals: []span{{StartS: day + 10, EndS: day + 611, Project: projectID}}}}); err != nil {
		t.Fatal(err)
	}
	id, err := a.freeze(ctx, ownerID, projectID, "first-reviewer", "", day, day+daySeconds, now)
	if err != nil {
		t.Fatal(err)
	}
	overlapID, err := a.freeze(ctx, ownerID, projectID, "first-reviewer", "", day-daySeconds, day+daySeconds, now)
	if err != nil {
		t.Fatal(err)
	}
	path, overlap := "/submissions/"+id, "/submissions/"+overlapID
	check := func(method, target string, session *http.Cookie, form string, want int, includes ...string) string {
		t.Helper()
		response := testRequest(a, method, target, "application/x-www-form-urlencoded", form, a.origin, "", session)
		body := response.Body.String()
		if response.Code != want {
			t.Fatalf("%s %s returned %d, want %d: %s", method, form, response.Code, want, body)
		}
		for _, fragment := range includes {
			if !strings.Contains(body, fragment) {
				t.Fatalf("missing %q from %s %s", fragment, method, target)
			}
		}
		return body
	}
	post := func(session *http.Cookie, form string, want int) { check("POST", path, session, form, want) }
	const grant = "action=grant&consent=yes&revision=0"
	const ask = "action=appeal&reason=private-appeal-note"
	const share = "action=share-appeal&consent=yes&reviewer=appeal-reviewer&appeal-revision="
	const firstGrantDecision = "action=decide-appeal&reason=Independent+decision&position=3&appeal-revision=1"
	const appealDecision = "action=decide-appeal&reason=Independent+decision&position=1&position=3&appeal-revision=3"
	post(builder, ask, 404)
	post(builder, grant, 303)
	post(first, "action=decide&reason=First+decision&position=1", 303)
	post(builder, "action=withdraw", 303)
	// Simulate a decision written before the reviewer identity was recorded separately.
	if _, err := a.db.Exec(ctx, `UPDATE submissions SET decision_reviewer=NULL WHERE id=$1`, id); err != nil {
		t.Fatal(err)
	}
	if err := migrate(ctx, a.db); err != nil {
		t.Fatal(err)
	}
	var migratedReviewer int64
	if err := a.db.QueryRow(ctx, `SELECT decision_reviewer FROM submissions WHERE id=$1`, id).Scan(&migratedReviewer); err != nil || migratedReviewer != firstID {
		t.Fatalf("first reviewer not preserved in migration: %d %v", migratedReviewer, err)
	}
	post(builder, ask, 303)
	post(builder, ask, 404)
	check("GET", path, builder, "", 200, "private-appeal-note", "Share appeal", "300 seconds approved in the first review")
	check("GET", path, second, "", 404)
	post(second, appealDecision, 404)
	post(builder, "action=share-appeal&reviewer=appeal-reviewer&appeal-revision=0", 400)
	post(builder, "action=share-appeal&consent=yes&reviewer=builder&appeal-revision=0", 400)
	post(builder, "action=share-appeal&consent=yes&reviewer=outsider&appeal-revision=0", 404)
	post(builder, "action=share-appeal&consent=yes&reviewer=first-reviewer&appeal-revision=0", 404)
	post(outsider, share+"0", 404)
	post(builder, share+"0", 303)
	post(builder, share+"1", 404)
	check("GET", "/submissions", second, "", 200, "Appeal shared")
	check("GET", path, second, "", 200, "private-appeal-note", "Approved in first review", "Save appeal decision")
	check("GET", path, first, "", 404)
	check("GET", path, outsider, "", 404)
	post(first, appealDecision, 404)
	post(second, "action=decide&reason=wrong+stage", 404)
	post(builder, "action=withdraw-appeal", 303)
	check("GET", path, second, "", 404)
	body := check("GET", "/submissions", second, "", 200)
	if strings.Contains(body, id) {
		t.Fatal("withdrawn appeal remained in the reviewer’s queue")
	}
	post(second, appealDecision, 404)
	post(builder, share+"0", 404)
	post(builder, share+"1", 303)
	post(second, firstGrantDecision, 404)
	if _, err := a.db.Exec(ctx, `UPDATE submissions SET appeal_grant_expires=now()-interval '1 minute' WHERE id=$1`, id); err != nil {
		t.Fatal(err)
	}
	check("GET", path, second, "", 404)
	post(second, appealDecision, 404)
	post(builder, share+"2", 303)

	check("POST", overlap, builder, grant, 303)
	check("POST", overlap, first, "action=decide&reason=Reviewed&position=2", 303)
	post(second, "action=decide-appeal&reason=Would+overlap&position=2&appeal-revision=3", 409)
	post(second, "action=decide-appeal&reason=Outside+claim&position=4&appeal-revision=3", 400)
	check("GET", path, builder, "", 200, "300 seconds approved", "Appeal shared")

	results := make(chan int, 2)
	for range 2 {
		go func() {
			results <- testRequest(a, "POST", path, "application/x-www-form-urlencoded", appealDecision, a.origin, "", second).Code
		}()
	}
	x, y := <-results, <-results
	if min(x, y) != 303 || max(x, y) != 404 {
		t.Fatalf("concurrent appeal decisions: %d and %d", x, y)
	}
	check("GET", path, builder, "", 200, "301 seconds approved", "300 seconds approved in the first review", "Independent decision")
	post(builder, share+"3", 404)
	if err := a.prepareRestore(ctx); err != nil {
		t.Fatal(err)
	}
	second = testLogin(t, a, "appeal-reviewer")
	check("GET", path, second, "", 404)
	builder = testLogin(t, a, "builder")
	check("GET", path, builder, "", 200, "Independent decision")
	check("POST", "/settings", builder, "action=delete&confirm=builder", 303)
	var count int
	if err := a.db.QueryRow(ctx, `SELECT (SELECT count(*) FROM submissions)+(SELECT count(*) FROM award_segments)`).Scan(&count); err != nil || count != 0 {
		t.Fatalf("deletion left appeal data or awards: %d %v", count, err)
	}
}

func TestRestoredAccountDeletionAndConsent(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	deleted := testLogin(t, a, "remove-me")
	remaining := testLogin(t, a, "keep-me")
	if err := a.bindDeletionJournal(ctx, privateTestDir(t), true); err == nil {
		t.Fatal("accepted an unrelated empty deletion volume")
	}
	if _, err := a.db.Exec(ctx, `CREATE TABLE snapshot_members AS SELECT * FROM members WHERE handle='remove-me'`); err != nil {
		t.Fatal(err)
	}
	var id string
	if err := a.db.QueryRow(ctx, `SELECT recovery_id::text FROM snapshot_members`).Scan(&id); err != nil {
		t.Fatal(err)
	}
	root := a.journal.(dirJournal)
	a.journal = dirJournal(filepath.Join(string(root), "missing"))
	remove := func() int {
		return testRequest(a, "POST", "/settings", "application/x-www-form-urlencoded", "action=delete&confirm=remove-me", a.origin, "", deleted).Code
	}
	if code := remove(); code != 503 {
		t.Fatalf("deletion without a journal: %d", code)
	}
	a.journal = root
	if code := remove(); code != 303 {
		t.Fatalf("deletion with durable journal: %d", code)
	}
	if info, err := os.Stat(filepath.Join(string(root), a.journalID, id)); err != nil || info.Size() != 0 {
		t.Fatalf("expected an empty marker for the removed identity: %v", err)
	}
	if _, err := a.db.Exec(ctx, `INSERT INTO members (id, handle, public, recovery_id) OVERRIDING SYSTEM VALUE
		SELECT id, handle, public, recovery_id FROM snapshot_members;
		INSERT INTO projects (member_id, label) SELECT id, 'Restored project' FROM members WHERE handle='remove-me';
		INSERT INTO devices (member_id, digest, label) SELECT id, decode('00','hex'), 'Laptop' FROM members WHERE handle='keep-me';
		INSERT INTO login_codes (member_id, digest, expires_at) SELECT id, decode('01','hex'), now()+interval '1 day' FROM members WHERE handle='keep-me';
		INSERT INTO pairing_codes (member_id, digest, expires_at, label) SELECT id, decode('02','hex'), now()+interval '1 day', 'Laptop' FROM members WHERE handle='keep-me';
		WITH project AS (INSERT INTO projects (member_id,label) SELECT id,'Kept project' FROM members WHERE handle='keep-me' RETURNING id,member_id)
		INSERT INTO submissions (owner,project,start_s,end_s,project_label,commit_url,grant_expires)
		SELECT member_id,id,100,200,'Kept project','',now()+interval '1 day' FROM project;`); err != nil {
		t.Fatal(err)
	}
	if err := a.bindDeletionJournal(ctx, string(root), true); err != nil {
		t.Fatal(err)
	}
	if err := a.prepareRestore(ctx); err != nil {
		t.Fatal(err)
	}
	var clean bool
	if err := a.db.QueryRow(ctx, `SELECT
		(SELECT count(*) FROM members WHERE handle='keep-me' AND NOT public)=1
		AND NOT EXISTS (SELECT 1 FROM members WHERE handle='remove-me')
		AND NOT EXISTS (SELECT 1 FROM projects WHERE label='Restored project')
		AND NOT EXISTS (SELECT 1 FROM login_codes)
		AND NOT EXISTS (SELECT 1 FROM pairing_codes)
		AND (SELECT count(*) FROM devices WHERE revoked_at IS NOT NULL)=1
		AND (SELECT count(*) FROM submissions WHERE revoked_at IS NOT NULL)=1`).Scan(&clean); err != nil || !clean {
		t.Fatalf("restored identity, public profile, key, or consent remained available: %v", err)
	}
	if got := testRequest(a, "GET", "/v1/dashboard/week", "", "", "", "", remaining); got.Code != 401 {
		t.Fatalf("restored browser session remained active: %d", got.Code)
	}
	_ = testLogin(t, a, "remove-me")
	if err := a.discardDeletedMembers(ctx); err != nil {
		t.Fatal(err)
	}
	if got := testRequest(a, "GET", "/p/remove-me", "", "", "", "", nil); got.Code != 200 {
		t.Fatalf("reusing a handle affected a new identity: %d", got.Code)
	}
}
