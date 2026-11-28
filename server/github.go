// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"regexp"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

var commitSHA = regexp.MustCompile(`^[0-9a-f]{40}$`)
var errCommitMissing = errors.New("public commit unavailable")
var errCommitLookup = errors.New("GitHub check unavailable")

var publicGitHubTransport = &http.Transport{
	DialContext:           (&net.Dialer{Timeout: 2 * time.Second}).DialContext,
	TLSHandshakeTimeout:   2 * time.Second,
	ResponseHeaderTimeout: 3 * time.Second,
	IdleConnTimeout:       30 * time.Second,
	MaxIdleConns:          2,
	MaxConnsPerHost:       4,
}

func splitCommitLink(link string) (repo, sha string, valid bool) {
	// A repository may itself be named "commit".
	index := strings.LastIndex(link, "/commit/")
	if index < 0 {
		return "", "", false
	}
	repo, sha = link[:index], link[index+len("/commit/"):]
	return repo, sha, repositoryPattern.MatchString(repo) && commitSHA.MatchString(sha) &&
		!strings.HasSuffix(repo, "/.") && !strings.HasSuffix(repo, "/..")
}

func githubCommitDate(ctx context.Context, transport http.RoundTripper, link string) (time.Time, error) {
	repo, sha, ok := splitCommitLink(link)
	if !ok {
		return time.Time{}, errCommitMissing
	}
	client := http.Client{
		Transport: transport,
		Timeout:   4 * time.Second,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet,
		"https://api.github.com/repos/"+strings.TrimPrefix(repo, "https://github.com/")+"/git/commits/"+sha, nil)
	if err != nil {
		return time.Time{}, errCommitLookup
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("X-GitHub-Api-Version", "2022-11-28")
	req.Header.Set("User-Agent", "Tandem (public commit check)")
	response, err := client.Do(req)
	if err != nil {
		return time.Time{}, errCommitLookup
	}
	defer response.Body.Close()
	if response.StatusCode == http.StatusNotFound {
		return time.Time{}, errCommitMissing
	}
	if response.StatusCode != http.StatusOK {
		return time.Time{}, errCommitLookup
	}
	const maxReply = 64 * 1024
	raw, err := io.ReadAll(io.LimitReader(response.Body, maxReply+1))
	if err != nil || len(raw) > maxReply {
		return time.Time{}, errCommitLookup
	}
	var result struct {
		SHA       string `json:"sha"`
		Committer struct {
			Date time.Time `json:"date"`
		} `json:"committer"`
	}
	if json.Unmarshal(raw, &result) != nil || result.SHA != sha || result.Committer.Date.IsZero() {
		return time.Time{}, errCommitLookup
	}
	return result.Committer.Date.UTC(), nil
}

func (a *application) checkCommit(w http.ResponseWriter, r *http.Request, id string, owner int64) {
	ctx := r.Context()
	path := "/submissions/" + id
	var link string
	var checked *time.Time
	err := a.db.QueryRow(ctx, `SELECT commit_url,commit_checked_at FROM submissions
		WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL AND commit_url<>''`,
		id, owner).Scan(&link, &checked)
	if errors.Is(err, pgx.ErrNoRows) {
		http.NotFound(w, r)
		return
	}
	if err != nil {
		reviewUnavailable(w)
		return
	}
	if checked != nil {
		http.Redirect(w, r, path, http.StatusSeeOther)
		return
	}
	transport := a.githubTransport
	if transport == nil {
		transport = publicGitHubTransport
	}
	date, err := githubCommitDate(ctx, transport, link)
	switch {
	case errors.Is(err, errCommitMissing):
		path += "?commit-check=missing"
	case err != nil:
		path += "?commit-check=unavailable"
	default:
		err = a.updateOwnClaim(ctx, `UPDATE submissions SET commit_checked_at=clock_timestamp(),commit_git_date=$4,
			evidence_revision=evidence_revision+1
			WHERE id=$1 AND owner=$2 AND grant_expires IS NULL AND revoked_at IS NULL AND commit_url=$3
			AND commit_checked_at IS NULL`, id, owner, link, date)
		if errors.Is(err, errReviewScope) {
			path += "?commit-check=changed"
		} else if err != nil {
			reviewUnavailable(w)
			return
		}
	}
	http.Redirect(w, r, path, http.StatusSeeOther)
}
