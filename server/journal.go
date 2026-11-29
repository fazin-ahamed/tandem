// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
)

// A deletionJournal records deleted accounts outside the database, so a restored database deletes them again.
// TANDEM_DELETION_DIR names a private directory, or gs://bucket/prefix on hosts without a lasting disk.
type deletionJournal interface {
	start(ctx context.Context, id string) error          // begin journal id in an empty location
	check(ctx context.Context, id string) error          // journal id must still be there
	record(ctx context.Context, id, member string) error // durable once it returns, and fine to repeat
	members(ctx context.Context, id string) ([]string, error)
}

func openJournal(location string) (deletionJournal, error) {
	if strings.HasPrefix(location, "gs://") {
		return newBucketJournal(location)
	}
	dir, err := openDeletionDir(location)
	if err != nil {
		return nil, err
	}
	return dirJournal(location), dir.Close()
}

func openDeletionDir(path string) (*os.File, error) {
	if !filepath.IsAbs(path) {
		return nil, errors.New("set TANDEM_DELETION_DIR to a private absolute directory or gs://bucket/prefix")
	}
	dir, err := os.Open(path)
	if err != nil {
		return nil, errors.New("account deletion journal is unavailable")
	}
	info, err := dir.Stat()
	if err != nil || !info.IsDir() || info.Mode().Perm()&0077 != 0 {
		dir.Close()
		return nil, errors.New("account deletion journal must be a private directory")
	}
	return dir, nil
}

// dirJournal keeps one folder per journal, holding one empty file per deleted account.
type dirJournal string

func (root dirJournal) start(_ context.Context, id string) error {
	dir, err := openDeletionDir(string(root))
	if err != nil {
		return err
	}
	defer dir.Close()
	entries, err := dir.ReadDir(-1)
	if err != nil || len(entries) != 0 {
		return errors.New("a new deletion journal requires an empty private directory")
	}
	if err := os.Mkdir(filepath.Join(string(root), id), 0700); err != nil {
		return err
	}
	return dir.Sync()
}

func (root dirJournal) check(_ context.Context, id string) error {
	dir, err := openDeletionDir(filepath.Join(string(root), id))
	if err != nil {
		return err
	}
	return dir.Close()
}

func (root dirJournal) record(_ context.Context, id, member string) error {
	path := filepath.Join(string(root), id)
	dir, err := openDeletionDir(path)
	if err != nil {
		return err
	}
	defer dir.Close()
	marker, err := os.OpenFile(filepath.Join(path, member), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err == nil {
		err = errors.Join(marker.Sync(), marker.Close())
	}
	if err != nil && !errors.Is(err, os.ErrExist) {
		return err
	}
	return dir.Sync()
}

func (root dirJournal) members(_ context.Context, id string) ([]string, error) {
	dir, err := openDeletionDir(filepath.Join(string(root), id))
	if err != nil {
		return nil, err
	}
	defer dir.Close()
	entries, err := dir.ReadDir(-1)
	if err != nil {
		return nil, err
	}
	ids := make([]string, 0, len(entries))
	for _, entry := range entries {
		if !entry.Type().IsRegular() || !uuidPattern.MatchString(entry.Name()) {
			return nil, errors.New("unexpected entry in account deletion journal")
		}
		ids = append(ids, entry.Name())
	}
	return ids, nil
}
