// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
)

// fakeStorage answers the few Cloud Storage JSON API calls the journal makes, and checks the access token.
type fakeStorage struct {
	mu      sync.Mutex
	objects map[string]bool
}

func (f *fakeStorage) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if r.Header.Get("Authorization") != "Bearer test-token" {
		w.WriteHeader(http.StatusUnauthorized)
		return
	}
	query := r.URL.Query()
	switch path := r.URL.EscapedPath(); {
	case r.Method == http.MethodPost && path == "/upload/storage/v1/b/tandem-journal/o":
		name := query.Get("name")
		if query.Get("uploadType") != "media" || query.Get("ifGenerationMatch") != "0" {
			w.WriteHeader(http.StatusBadRequest)
		} else if f.objects[name] {
			w.WriteHeader(http.StatusPreconditionFailed)
		} else {
			f.objects[name] = true
		}
	case r.Method == http.MethodGet && path == "/storage/v1/b/tandem-journal/o":
		var names []string
		for name := range f.objects {
			if strings.HasPrefix(name, query.Get("prefix")) {
				names = append(names, name)
			}
		}
		slices.Sort(names)
		first, _ := strconv.Atoi(query.Get("pageToken"))
		size, _ := strconv.Atoi(query.Get("maxResults"))
		last := min(first+size, len(names))
		page := map[string]any{}
		items := []map[string]string{}
		for _, name := range names[first:last] {
			items = append(items, map[string]string{"name": name})
		}
		page["items"] = items
		if last < len(names) {
			page["nextPageToken"] = strconv.Itoa(last)
		}
		_ = json.NewEncoder(w).Encode(page)
	case r.Method == http.MethodGet && strings.HasPrefix(path, "/storage/v1/b/tandem-journal/o/"):
		name, _ := url.PathUnescape(strings.TrimPrefix(path, "/storage/v1/b/tandem-journal/o/"))
		if !f.objects[name] {
			w.WriteHeader(http.StatusNotFound)
		}
	default:
		w.WriteHeader(http.StatusNotFound)
	}
}

func fakeBucket(t *testing.T, store *fakeStorage, location string) *bucketJournal {
	t.Helper()
	server := httptest.NewServer(store)
	t.Cleanup(server.Close)
	journal, err := newBucketJournal(location)
	if err != nil {
		t.Fatal(err)
	}
	journal.api, journal.pageSize = server.URL, 2
	journal.token = func(context.Context) (string, error) { return "test-token", nil }
	return journal
}

// Every journal must behave the same way: start only where empty, keep what it records, and fail loudly
// when it isn't the journal the database expects.
func journalContract(t *testing.T, journal deletionJournal) {
	t.Helper()
	ctx := context.Background()
	const id, other = "11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222"
	if err := journal.start(ctx, id); err != nil {
		t.Fatal(err)
	}
	if err := journal.start(ctx, other); err == nil {
		t.Fatal("started a second journal in a used location")
	}
	if err := journal.check(ctx, id); err != nil {
		t.Fatal(err)
	}
	if err := journal.check(ctx, other); err == nil {
		t.Fatal("accepted a journal that was never started")
	}
	if got, err := journal.members(ctx, id); err != nil || len(got) != 0 {
		t.Fatalf("new journal: %v %v", got, err)
	}
	if _, err := journal.members(ctx, other); err == nil {
		t.Fatal("read an unknown journal as empty, which would skip deletions")
	}
	var want []string
	for _, digit := range []string{"3", "4", "5", "6", "7"} {
		member := strings.ReplaceAll("a0000000-0000-4000-8000-000000000000", "a", digit)
		want = append(want, member)
		for range 2 { // recording twice is fine
			if err := journal.record(ctx, id, member); err != nil {
				t.Fatal(err)
			}
		}
	}
	got, err := journal.members(ctx, id)
	slices.Sort(got)
	if err != nil || !slices.Equal(got, want) {
		t.Fatalf("members: %v %v, want %v", got, err, want)
	}
}

func TestDirectoryJournal(t *testing.T) {
	root := filepath.Join(t.TempDir(), "journal")
	if err := os.Mkdir(root, 0700); err != nil {
		t.Fatal(err)
	}
	journal, err := openJournal(root)
	if err != nil {
		t.Fatal(err)
	}
	journalContract(t, journal)
	shared := filepath.Join(t.TempDir(), "shared")
	if err := os.Mkdir(shared, 0755); err != nil {
		t.Fatal(err)
	}
	if _, err := openJournal(shared); err == nil {
		t.Fatal("accepted a journal other users can read")
	}
}

func TestBucketJournal(t *testing.T) {
	store := &fakeStorage{objects: map[string]bool{}}
	journalContract(t, fakeBucket(t, store, "gs://tandem-journal/deletions/"))
	for name := range store.objects {
		if !strings.HasPrefix(name, "deletions/") {
			t.Fatalf("wrote outside the prefix: %s", name)
		}
	}
	store.objects["deletions/11111111-1111-4111-8111-111111111111/notes.txt"] = true
	if _, err := fakeBucket(t, store, "gs://tandem-journal/deletions").members(context.Background(), "11111111-1111-4111-8111-111111111111"); err == nil {
		t.Fatal("accepted an unexpected object in the journal")
	}
	refused := fakeBucket(t, &fakeStorage{objects: map[string]bool{}}, "gs://tandem-journal")
	refused.token = func(context.Context) (string, error) { return "wrong", nil }
	if err := refused.record(context.Background(), "x", "11111111-1111-4111-8111-111111111111"); err == nil {
		t.Fatal("a refused write counted as recorded")
	}
	for _, bad := range []string{"gs://", "gs://Bad_Bucket!", "gs://../x"} {
		if _, err := newBucketJournal(bad); err == nil {
			t.Fatalf("accepted %q", bad)
		}
	}
}

func TestMetadataTokenIsReused(t *testing.T) {
	calls := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Metadata-Flavor") != "Google" {
			w.WriteHeader(http.StatusForbidden)
			return
		}
		calls++
		_, _ = w.Write([]byte(`{"access_token":"abc","expires_in":3600,"token_type":"Bearer"}`))
	}))
	defer server.Close()
	token := metadataToken(server.Client(), server.URL)
	for range 3 {
		if got, err := token(context.Background()); err != nil || got != "abc" {
			t.Fatalf("token %q %v", got, err)
		}
	}
	if calls != 1 {
		t.Fatalf("asked the metadata server %d times", calls)
	}
}
