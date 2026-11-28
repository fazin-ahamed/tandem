// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"

	"github.com/jackc/pgx/v5"
)

func openDeletionDir(path string) (*os.File, error) {
	if !filepath.IsAbs(path) {
		return nil, errors.New("set TANDEM_DELETION_DIR to a private absolute directory")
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

func (a *application) bindDeletionJournal(ctx context.Context, root string, restore bool) error {
	dir, err := openDeletionDir(root)
	if err != nil {
		return err
	}
	defer dir.Close()
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(204812559)`); err != nil {
		return err
	}
	var id string
	err = tx.QueryRow(ctx, `SELECT id::text FROM deletion_journal`).Scan(&id)
	if !restore && errors.Is(err, pgx.ErrNoRows) {
		entries, err := dir.ReadDir(-1)
		if err != nil || len(entries) != 0 {
			return errors.New("a new deletion journal requires an empty private directory")
		}
		if err := tx.QueryRow(ctx, `INSERT INTO deletion_journal DEFAULT VALUES RETURNING id::text`).Scan(&id); err != nil {
			return err
		}
		if err := os.Mkdir(filepath.Join(root, id), 0700); err != nil {
			return err
		}
		if err := dir.Sync(); err != nil {
			return err
		}
	} else if err != nil {
		return errors.New("backup predates the account deletion journal or the database is unavailable")
	}
	journal := filepath.Join(root, id)
	bound, err := openDeletionDir(journal)
	if err != nil {
		return errors.New("database requires its original account deletion journal")
	}
	bound.Close()
	if err := tx.Commit(ctx); err != nil {
		return err
	}
	a.deletionDir = journal
	return nil
}

func (a *application) deleteMember(ctx context.Context, member int64) error {
	dir, err := openDeletionDir(a.deletionDir)
	if err != nil {
		return err
	}
	defer dir.Close()
	var id string
	err = a.db.QueryRow(ctx, `SELECT recovery_id::text FROM members WHERE id=$1`, member).Scan(&id)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	// Record the opaque identity durably before PostgreSQL can acknowledge deletion.
	marker, err := os.OpenFile(filepath.Join(a.deletionDir, id), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err == nil {
		err = errors.Join(marker.Sync(), marker.Close())
	}
	if err != nil && !errors.Is(err, os.ErrExist) {
		return err
	}
	if err := dir.Sync(); err != nil {
		return err
	}
	_, err = a.db.Exec(ctx, `DELETE FROM members WHERE recovery_id=$1`, id)
	return err
}

func (a *application) discardDeletedMembers(ctx context.Context) error {
	dir, err := openDeletionDir(a.deletionDir)
	if err != nil {
		return err
	}
	defer dir.Close()
	entries, err := dir.ReadDir(-1)
	if err != nil {
		return err
	}
	ids := make([]string, 0, len(entries))
	for _, entry := range entries {
		if !entry.Type().IsRegular() || !uuidPattern.MatchString(entry.Name()) {
			return errors.New("unexpected entry in account deletion journal")
		}
		ids = append(ids, entry.Name())
	}
	_, err = a.db.Exec(ctx, `DELETE FROM members WHERE recovery_id = ANY($1::text[]::uuid[])`, ids)
	return err
}

func (a *application) prepareRestore(ctx context.Context) error {
	if err := a.discardDeletedMembers(ctx); err != nil {
		return err
	}
	// A backup can predate a credential revocation, consent withdrawal, or privacy change.
	_, err := a.db.Exec(ctx, `DELETE FROM login_codes;
		DELETE FROM pairing_codes;
		DELETE FROM sessions;
		UPDATE devices SET revoked_at=now() WHERE revoked_at IS NULL;
		UPDATE members SET public=false WHERE public;
		UPDATE submissions SET revoked_at=coalesce(revoked_at,now()), appeal_grant_expires=NULL
		WHERE revoked_at IS NULL OR appeal_grant_expires IS NOT NULL;`)
	return err
}
