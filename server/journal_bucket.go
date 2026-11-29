// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"
)

// bucketJournal keeps the deletion journal in Cloud Storage, for hosts such as Cloud Run that have no lasting
// disk. Each record is an empty object created only if it doesn't exist yet. Cloud Storage has it durably once
// it acknowledges the upload, and lists it straight away. The service needs to create, read and list objects,
// and should not be allowed to delete them.
type bucketJournal struct {
	api, bucket, prefix string
	token               func(context.Context) (string, error) // nil for a local emulator
	client              *http.Client
	pageSize            int
}

const (
	storageAPI       = "https://storage.googleapis.com"
	metadataTokenURL = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token"
	journalStart     = ".journal"
)

var bucketPattern = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]{1,220}[a-z0-9]$`)

func newBucketJournal(location string) (*bucketJournal, error) {
	bucket, prefix, _ := strings.Cut(strings.TrimPrefix(location, "gs://"), "/")
	if !bucketPattern.MatchString(bucket) {
		return nil, errors.New("TANDEM_DELETION_DIR must look like gs://bucket or gs://bucket/prefix")
	}
	if prefix = strings.Trim(prefix, "/"); prefix != "" {
		prefix += "/"
	}
	client := &http.Client{Timeout: 10 * time.Second}
	journal := &bucketJournal{api: storageAPI, bucket: bucket, prefix: prefix, client: client, pageSize: 1000,
		token: metadataToken(client, metadataTokenURL)}
	// Google's usual variable for a local Cloud Storage emulator, which needs no credentials.
	if host := os.Getenv("STORAGE_EMULATOR_HOST"); host != "" {
		if !strings.Contains(host, "://") {
			host = "http://" + host
		}
		journal.api, journal.token = strings.TrimSuffix(host, "/"), nil
	}
	return journal, nil
}

// metadataToken gets the service account's access token from the Google metadata server and reuses it until
// shortly before it expires.
func metadataToken(client *http.Client, endpoint string) func(context.Context) (string, error) {
	var mu sync.Mutex
	var token string
	var expires time.Time
	return func(ctx context.Context) (string, error) {
		mu.Lock()
		defer mu.Unlock()
		if time.Until(expires) > time.Minute {
			return token, nil
		}
		request, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint, nil)
		if err != nil {
			return "", err
		}
		request.Header.Set("Metadata-Flavor", "Google")
		response, err := client.Do(request)
		if err != nil {
			return "", errors.New("could not get Google Cloud credentials")
		}
		defer response.Body.Close()
		var answer struct {
			Token     string `json:"access_token"`
			ExpiresIn int    `json:"expires_in"`
		}
		if response.StatusCode != http.StatusOK || json.NewDecoder(io.LimitReader(response.Body, 64<<10)).Decode(&answer) != nil || answer.Token == "" {
			return "", errors.New("could not get Google Cloud credentials")
		}
		token, expires = answer.Token, time.Now().Add(time.Duration(answer.ExpiresIn)*time.Second)
		return token, nil
	}
}

func (j *bucketJournal) call(ctx context.Context, method, path string, query url.Values) (int, []byte, error) {
	request, err := http.NewRequestWithContext(ctx, method, j.api+path+"?"+query.Encode(), nil)
	if err != nil {
		return 0, nil, err
	}
	if j.token != nil {
		token, err := j.token(ctx)
		if err != nil {
			return 0, nil, err
		}
		request.Header.Set("Authorization", "Bearer "+token)
	}
	response, err := j.client.Do(request)
	if err != nil {
		return 0, nil, errors.New("Cloud Storage is unreachable")
	}
	defer response.Body.Close()
	body, err := io.ReadAll(io.LimitReader(response.Body, 4<<20))
	return response.StatusCode, body, err
}

// create makes an empty object unless it already exists, which it reports.
func (j *bucketJournal) create(ctx context.Context, name string) (bool, error) {
	status, _, err := j.call(ctx, http.MethodPost, "/upload/storage/v1/b/"+url.PathEscape(j.bucket)+"/o",
		url.Values{"uploadType": {"media"}, "name": {name}, "ifGenerationMatch": {"0"}})
	switch {
	case err != nil:
		return false, err
	case status == http.StatusOK:
		return false, nil
	case status == http.StatusPreconditionFailed:
		return true, nil
	}
	return false, fmt.Errorf("Cloud Storage refused to write the deletion journal (HTTP %d)", status)
}

// list returns object names under prefix, stopping early once it has at least limit names (0 for all).
func (j *bucketJournal) list(ctx context.Context, prefix string, limit int) ([]string, error) {
	query := url.Values{"prefix": {prefix}, "fields": {"items(name),nextPageToken"}, "maxResults": {strconv.Itoa(j.pageSize)}}
	var names []string
	for {
		status, body, err := j.call(ctx, http.MethodGet, "/storage/v1/b/"+url.PathEscape(j.bucket)+"/o", query)
		if err != nil {
			return nil, err
		}
		var page struct {
			Items []struct {
				Name string `json:"name"`
			} `json:"items"`
			Next string `json:"nextPageToken"`
		}
		if status != http.StatusOK || json.Unmarshal(body, &page) != nil {
			return nil, fmt.Errorf("Cloud Storage refused to list the deletion journal (HTTP %d)", status)
		}
		for _, item := range page.Items {
			names = append(names, item.Name)
		}
		if page.Next == "" || (limit > 0 && len(names) >= limit) {
			return names, nil
		}
		query.Set("pageToken", page.Next)
	}
}

func (j *bucketJournal) start(ctx context.Context, id string) error {
	names, err := j.list(ctx, j.prefix, 1)
	if err != nil {
		return err
	}
	if len(names) != 0 {
		return errors.New("a new deletion journal requires an empty bucket location")
	}
	existed, err := j.create(ctx, j.prefix+id+"/"+journalStart)
	if err == nil && existed {
		err = errors.New("a new deletion journal requires an empty bucket location")
	}
	return err
}

func (j *bucketJournal) check(ctx context.Context, id string) error {
	status, _, err := j.call(ctx, http.MethodGet,
		"/storage/v1/b/"+url.PathEscape(j.bucket)+"/o/"+url.PathEscape(j.prefix+id+"/"+journalStart), url.Values{})
	if err == nil && status != http.StatusOK {
		err = fmt.Errorf("account deletion journal is unavailable (HTTP %d)", status)
	}
	return err
}

func (j *bucketJournal) record(ctx context.Context, id, member string) error {
	if !uuidPattern.MatchString(member) {
		return errors.New("invalid account identity")
	}
	_, err := j.create(ctx, j.prefix+id+"/"+member)
	return err
}

func (j *bucketJournal) members(ctx context.Context, id string) ([]string, error) {
	names, err := j.list(ctx, j.prefix+id+"/", 0)
	if err != nil {
		return nil, err
	}
	started := false
	ids := make([]string, 0, len(names))
	for _, name := range names {
		switch entry := strings.TrimPrefix(name, j.prefix+id+"/"); {
		case entry == journalStart:
			started = true
		case uuidPattern.MatchString(entry):
			ids = append(ids, entry)
		default:
			return nil, errors.New("unexpected entry in account deletion journal")
		}
	}
	// An empty listing without the start object means the wrong place, not that nobody was deleted.
	if !started {
		return nil, errors.New("account deletion journal is unavailable")
	}
	return ids, nil
}
