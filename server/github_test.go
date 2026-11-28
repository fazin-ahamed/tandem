// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"testing"
	"time"
)

type githubTestTransport func(*http.Request) (*http.Response, error)

func (transport githubTestTransport) RoundTrip(r *http.Request) (*http.Response, error) {
	return transport(r)
}

func TestGitHubCommitChecksExactPublicObject(t *testing.T) {
	sha := strings.Repeat("a", 40)
	link := "https://github.com/tester/commit/commit/" + sha
	expected := "https://api.github.com/repos/tester/commit/git/commits/" + sha
	date := "2026-01-02T03:04:05Z"
	reply := fmt.Sprintf(`{"sha":%q,"committer":{"date":%q},"message":"unused"}`, sha, date)
	for _, check := range []struct {
		name   string
		status int
		body   string
		want   error
	}{
		{"commit", 200, reply, nil},
		{"wrong SHA", 200, strings.Replace(reply, sha, strings.Repeat("b", 40), 1), errCommitLookup},
		{"missing date", 200, fmt.Sprintf(`{"sha":%q}`, sha), errCommitLookup},
		{"oversize", 200, reply + strings.Repeat(" ", 65_536), errCommitLookup},
		{"private or missing", 404, "", errCommitMissing},
		{"redirect", 301, "", errCommitLookup},
		{"rate limited", 429, "", errCommitLookup},
	} {
		t.Run(check.name, func(t *testing.T) {
			calls := 0
			got, err := githubCommitDate(context.Background(), githubTestTransport(func(r *http.Request) (*http.Response, error) {
				calls++
				if r.URL.String() != expected || r.Method != http.MethodGet || r.Header.Get("Authorization") != "" ||
					r.Header.Get("Cookie") != "" || r.Body != nil {
					t.Fatal("unexpected public commit request")
				}
				return &http.Response{StatusCode: check.status, Body: io.NopCloser(strings.NewReader(check.body)),
					Header: http.Header{"Location": {"https://untrusted.invalid/"}}}, nil
			}), link)
			if calls != 1 || !errors.Is(err, check.want) || err == nil && got.Format(time.RFC3339) != date {
				t.Fatalf("calls=%d date=%v err=%v", calls, got, err)
			}
		})
	}
	for _, link := range []string{
		link + "?token=value", link + "/other", "https://elsewhere.test/a/b/commit/" + sha,
		"https://github.com/a/../commit/" + sha, "https://github.com/a/b/commit/main",
	} {
		_, err := githubCommitDate(context.Background(), githubTestTransport(func(r *http.Request) (*http.Response, error) {
			t.Fatal("made a request for an invalid commit link")
			return nil, nil
		}), link)
		if !errors.Is(err, errCommitMissing) {
			t.Fatalf("invalid link accepted: %q", link)
		}
	}
}
