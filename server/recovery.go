// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"errors"
	"fmt"

	"github.com/jackc/pgx/v5"
)

func (a *application) bindDeletionJournal(ctx context.Context, location string, restore bool) error {
	journal, err := openJournal(location)
	if err != nil {
		return err
	}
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
		if err := tx.QueryRow(ctx, `INSERT INTO deletion_journal DEFAULT VALUES RETURNING id::text`).Scan(&id); err != nil {
			return err
		}
		if err := journal.start(ctx, id); err != nil {
			return err
		}
	} else if err != nil {
		return errors.New("backup predates the account deletion journal or the database is unavailable")
	}
	if err := journal.check(ctx, id); err != nil {
		return fmt.Errorf("database requires its original account deletion journal: %w", err)
	}
	if err := tx.Commit(ctx); err != nil {
		return err
	}
	a.journal, a.journalID = journal, id
	return nil
}

func (a *application) deleteMember(ctx context.Context, member int64) error {
	var id string
	err := a.db.QueryRow(ctx, `SELECT recovery_id::text FROM members WHERE id=$1`, member).Scan(&id)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	// Record the opaque identity durably before PostgreSQL can acknowledge deletion.
	if err := a.journal.record(ctx, a.journalID, id); err != nil {
		return err
	}
	_, err = a.db.Exec(ctx, `DELETE FROM members WHERE recovery_id=$1`, id)
	return err
}

func (a *application) discardDeletedMembers(ctx context.Context) error {
	ids, err := a.journal.members(ctx, a.journalID)
	if err != nil {
		return err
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
