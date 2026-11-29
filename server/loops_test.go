// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"testing"
	"time"
)

func testRun(at int64, result, by string, edits, prompts int, agent bool) loopRun {
	return loopRun{AtS: at, Result: result, By: by, Edits: edits, Prompts: prompts, Agent: agent}
}

func TestLoopsAreMeasuredFromTheFrozenLedger(t *testing.T) {
	ledger := []rangeView{{Position: 1, StartS: 100, EndS: 200, Sample: "random"}, {Position: 2, StartS: 300, EndS: 500}}
	mine := problemLoop{Tool: "npm test", Outcome: "solved", Runs: []loopRun{
		testRun(150, "fail", "you", 0, 0, false), testRun(320, "fail", "agent", 0, 0, true), testRun(400, "pass", "you", 0, 0, true)}}
	overlapping := problemLoop{Tool: "tsc", Outcome: "open", Runs: []loopRun{
		testRun(310, "fail", "agent", 0, 0, false), testRun(450, "fail", "agent", 2, 0, false)}}
	alone := problemLoop{Tool: "ruff", Outcome: "solved", Runs: []loopRun{
		testRun(460, "fail", "agent", 0, 0, false), testRun(490, "pass", "agent", 0, 0, true)}}
	views, struggled := viewLoops([]problemLoop{mine, overlapping, alone}, ledger)
	if views[0].LedgerSeconds != 150 || views[0].Attempts != 2 || views[0].YourAttempts != 1 || len(views[0].Samples) != 1 {
		t.Fatalf("first loop: %+v", views[0])
	}
	if views[2].Badge() != "Solved by the agent alone" || views[2].YourAttempts != 0 {
		t.Fatalf("agent loop: %+v", views[2])
	}
	// 150-200 and 300-450: the two loops the builder worked share 310-400, and the agent's own loop adds nothing.
	if struggled != 200 {
		t.Fatalf("struggle seconds = %d, want 200", struggled)
	}
	annotate(ledger, views)
	if len(ledger[0].Loops) != 1 || !strings.Contains(ledger[0].Loops[0], "1 of 2 attempts by the builder") ||
		len(ledger[1].Loops) != 3 {
		t.Fatalf("range notes: %+v", ledger)
	}
}

func TestLoopPacketsAreBounded(t *testing.T) {
	ok := problemLoop{Tool: "cargo test", Outcome: "solved", Runs: []loopRun{
		testRun(100, "fail", "you", 0, 0, false), testRun(150, "pass", "you", 1, 0, false)}}
	if !ok.valid(100, 200) {
		t.Fatal("a plain loop was refused")
	}
	for name, change := range map[string]func(*problemLoop){
		"a command line as the tool": func(p *problemLoop) { p.Tool = "pytest tests/private_name.py" },
		"a path as the tool":         func(p *problemLoop) { p.Tool = "./run" },
		"solved without a pass":      func(p *problemLoop) { p.Runs[1].Result = "fail" },
		"opened by a pass":           func(p *problemLoop) { p.Runs[0].Result = "pass" },
		"a run outside the claim":    func(p *problemLoop) { p.Runs[1].AtS = 200 },
		"runs out of order":          func(p *problemLoop) { p.Runs[1].AtS = 99 },
		"an unknown author":          func(p *problemLoop) { p.Runs[0].By = "robot" },
		"negative edits":             func(p *problemLoop) { p.Runs[1].Edits = -1 },
		"no runs":                    func(p *problemLoop) { p.Runs = nil },
	} {
		loop := ok
		loop.Runs = append([]loopRun(nil), ok.Runs...)
		change(&loop)
		if loop.valid(100, 200) {
			t.Errorf("accepted %s", name)
		}
	}
}

func TestRecorderSendsEvidenceToADraftOnly(t *testing.T) {
	a := testApplication(t)
	ctx := context.Background()
	builder := testLogin(t, a, "loop-builder")
	reviewer := testLogin(t, a, "loop-reviewer")
	testLogin(t, a, "loop-stranger")
	if _, err := a.db.Exec(ctx, `INSERT INTO reviewers (member_id) SELECT id FROM members WHERE handle='loop-reviewer'`); err != nil {
		t.Fatal(err)
	}
	var ownerID, strangerID int64
	if err := a.db.QueryRow(ctx, `SELECT id FROM members WHERE handle='loop-builder'`).Scan(&ownerID); err != nil {
		t.Fatal(err)
	}
	if err := a.db.QueryRow(ctx, `SELECT id FROM members WHERE handle='loop-stranger'`).Scan(&strangerID); err != nil {
		t.Fatal(err)
	}
	var projectID string
	if err := a.db.QueryRow(ctx, `INSERT INTO projects(member_id,label) VALUES ($1,'Parser') RETURNING id`, ownerID).Scan(&projectID); err != nil {
		t.Fatal(err)
	}
	token, stranger := secret(), secret()
	if err := a.addDevice(ctx, ownerID, "Laptop", token); err != nil {
		t.Fatal(err)
	}
	if err := a.addDevice(ctx, strangerID, "Other", stranger); err != nil {
		t.Fatal(err)
	}
	now := time.Now().Unix()
	day := utcDay(now - 2*daySeconds)
	if err := a.saveDays(ctx, token, []syncDay{{Day: day, Revision: 1,
		Intervals: []span{{StartS: day + 100, EndS: day + 700, Project: projectID}}}}); err != nil {
		t.Fatal(err)
	}
	id, err := a.freeze(ctx, ownerID, projectID, "loop-reviewer", "", day, day+daySeconds, now)
	if err != nil {
		t.Fatal(err)
	}
	// A recorder has no browser origin: its device key is what lets it in.
	device := func(method, path, key, body string) (int, string) {
		response := testRequest(a, method, path, "application/json", body, "", key, nil)
		return response.Code, response.Body.String()
	}
	code, body := device("GET", "/v1/claims", token, "")
	var listed struct {
		Claims []openClaim `json:"claims"`
	}
	if code != 200 || json.Unmarshal([]byte(body), &listed) != nil || len(listed.Claims) != 1 || listed.Claims[0].ID != id ||
		listed.Claims[0].Project != projectID || len(listed.Claims[0].Windows) == 0 || !listed.Claims[0].Runs {
		t.Fatalf("open claims: %d %s", code, body)
	}
	if code, _ := device("GET", "/v1/claims", secret(), ""); code != 401 {
		t.Fatalf("an unknown key listed claims: %d", code)
	}
	if code, body := device("GET", "/v1/claims", stranger, ""); code != 200 || strings.Contains(body, id) {
		t.Fatalf("another member saw the claim: %d %s", code, body)
	}
	packet := fmt.Sprintf(`{"kind":"loops","version":1,"submission":%q,"loops":[{"tool":"cargo test","outcome":"solved","runs":[
		{"at_s":%d,"result":"fail","by":"you","edits":0,"prompts":0,"agent":false},
		{"at_s":%d,"result":"pass","by":"you","edits":3,"prompts":0,"agent":false}]}]}`, id, day+200, day+500)
	path := "/v1/claims/" + id + "/evidence"
	if code, _ := device("POST", path, stranger, packet); code != 404 {
		t.Fatalf("another member's device added evidence: %d", code)
	}
	if code, _ := device("POST", path, token, strings.Replace(packet, "cargo test", "cargo test --secret", 1)); code != 400 {
		t.Fatalf("a command line was accepted: %d", code)
	}
	if code, body := device("POST", path, token, packet); code != 204 {
		t.Fatalf("attach loops: %d %s", code, body)
	}
	page := "/submissions/" + id
	preview := testRequest(a, "GET", page, "", "", "", "", builder).Body.String()
	for _, expected := range []string{"How problems were worked through", "cargo test", "5m of frozen time inside",
		"1 attempt, 1 by the builder", "Remove problem loops", "Add evidence from your recorder"} {
		if !strings.Contains(preview, expected) {
			t.Fatalf("builder preview lacks %q", expected)
		}
	}
	if code := testRequest(a, "GET", page, "", "", "", "", reviewer).Code; code != 404 {
		t.Fatalf("the reviewer saw an unshared draft: %d", code)
	}
	post := func(form string) int {
		return testRequest(a, "POST", page, "application/x-www-form-urlencoded", form, a.origin, "", builder).Code
	}
	var revision int64
	if err := a.db.QueryRow(ctx, `SELECT evidence_revision FROM submissions WHERE id=$1`, id).Scan(&revision); err != nil || revision == 0 {
		t.Fatalf("adding loops must ask for consent again: %d %v", revision, err)
	}
	if code := post("action=remove-loops"); code != 303 {
		t.Fatalf("remove loops: %d", code)
	}
	if strings.Contains(testRequest(a, "GET", page, "", "", "", "", builder).Body.String(), "How problems were worked through") {
		t.Fatal("removed loops still show")
	}
	if code, _ := device("POST", path, token, packet); code != 204 {
		t.Fatalf("attach again: %d", code)
	}
	testRequest(a, "GET", page, "", "", "", "", builder)
	if err := a.db.QueryRow(ctx, `SELECT evidence_revision FROM submissions WHERE id=$1`, id).Scan(&revision); err != nil {
		t.Fatal(err)
	}
	if code := post(fmt.Sprintf("action=grant&consent=yes&revision=%d", revision)); code != 303 {
		t.Fatalf("share: %d", code)
	}
	if shared := testRequest(a, "GET", page, "", "", "", "", reviewer).Body.String(); !strings.Contains(shared, "cargo test") ||
		!strings.Contains(shared, "During a cargo test problem") || strings.Contains(shared, "Remove problem loops") {
		t.Fatal("the reviewer did not get the shared loops")
	}
	if code, _ := device("POST", path, token, packet); code != 404 {
		t.Fatalf("a shared claim took more evidence: %d", code)
	}
}
