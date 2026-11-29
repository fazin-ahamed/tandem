// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	_ "embed"
	"encoding/base64"
	"errors"
	"fmt"
	"log"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"path/filepath"
	"regexp"
	"syscall"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

//go:embed schema.sql
var schema string

var (
	handlePattern = regexp.MustCompile(`^[a-z0-9][a-z0-9-]{1,30}[a-z0-9]$`)
	secretPattern = regexp.MustCompile(`^[A-Za-z0-9_-]{43}$`)
)

func digest(value string) []byte {
	sum := sha256.Sum256([]byte(value))
	return sum[:]
}

func secret() string {
	var bytes [32]byte
	rand.Read(bytes[:])
	return base64.RawURLEncoding.EncodeToString(bytes[:])
}

func migrate(ctx context.Context, db *pgxpool.Pool) error {
	tx, err := db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(204812559)`); err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, schema); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func invite(ctx context.Context, db *pgxpool.Pool, handle string) (string, error) {
	if !handlePattern.MatchString(handle) {
		return "", errors.New("use a 3–32 character lowercase handle with letters, digits, or hyphens")
	}
	code := secret()
	_, err := db.Exec(ctx, `WITH account AS (
		INSERT INTO members (handle) VALUES ($1) ON CONFLICT (handle) DO UPDATE SET handle=excluded.handle RETURNING id
	) INSERT INTO login_codes (digest, member_id, expires_at) SELECT $2, id, now() + interval '15 minutes' FROM account`, handle, digest(code))
	return code, err
}

func main() {
	if err := run(); err != nil {
		log.Fatal(err)
	}
}

func run() error {
	restore := len(os.Args) == 2 && os.Args[1] == "prepare-restore"
	expireOnly := len(os.Args) == 2 && os.Args[1] == "expire"
	if !restore && !expireOnly && len(os.Args) != 1 && !(len(os.Args) == 3 && (os.Args[1] == "invite" || os.Args[1] == "reviewer")) {
		return errors.New("usage: tandem-server [invite HANDLE | reviewer HANDLE | prepare-restore | expire]")
	}
	connection := os.Getenv("DATABASE_URL")
	if connection == "" {
		return errors.New("set DATABASE_URL")
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	startup, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	db, err := pgxpool.New(startup, connection)
	if err != nil {
		return errors.New("invalid database configuration")
	}
	defer db.Close()
	app := &application{db: db}
	if !restore {
		if err := migrate(startup, db); err != nil {
			return errors.New("could not initialize the PostgreSQL schema")
		}
	}
	if err := app.bindDeletionJournal(startup, os.Getenv("TANDEM_DELETION_DIR"), restore); err != nil {
		return fmt.Errorf("could not open account deletion journal: %w", err)
	}
	if restore {
		if err := migrate(startup, db); err != nil {
			return errors.New("could not update the restored PostgreSQL schema")
		}
		if err := app.prepareRestore(startup); err != nil {
			return fmt.Errorf("could not prepare restored database: %w", err)
		}
		return nil
	}
	if err := app.discardDeletedMembers(startup); err != nil {
		return errors.New("could not apply the account deletion journal; check TANDEM_DELETION_DIR")
	}
	if expireOnly {
		// Hosts that sleep between visits run this on a schedule, in place of the service's hourly retention.
		if err := app.expire(startup); err != nil {
			return errors.New("could not run data retention")
		}
		return nil
	}
	if len(os.Args) == 3 {
		if os.Args[1] == "reviewer" {
			result, err := db.Exec(startup, `INSERT INTO reviewers (member_id) SELECT id FROM members WHERE handle=$1 ON CONFLICT (member_id) DO UPDATE SET member_id=excluded.member_id`, os.Args[2])
			if err != nil || result.RowsAffected() != 1 {
				return errors.New("reviewer must be an existing member")
			}
			return nil
		}
		code, err := invite(startup, db, os.Args[2])
		if err != nil {
			return err
		}
		fmt.Println(code)
		return nil
	}

	origin := os.Getenv("TANDEM_ORIGIN")
	if origin == "" {
		origin = "http://127.0.0.1:8080"
	}
	parsed, err := url.Parse(origin)
	if err != nil || parsed.Host == "" || origin != parsed.Scheme+"://"+parsed.Host || parsed.User != nil ||
		(parsed.Scheme != "https" && !(parsed.Scheme == "http" && parsed.Hostname() == "127.0.0.1")) {
		return errors.New("TANDEM_ORIGIN must be an HTTPS origin or a local 127.0.0.1 HTTP origin")
	}
	listen := os.Getenv("TANDEM_LISTEN")
	if listen == "" {
		listen = "127.0.0.1:8080"
	}
	bindHost, _, err := net.SplitHostPort(listen)
	if err != nil || (parsed.Scheme == "http" && bindHost != "127.0.0.1") {
		return errors.New("TANDEM_LISTEN must be host:port and use 127.0.0.1 in HTTP development mode")
	}
	root := os.Getenv("TANDEM_ASSETS")
	if root == "" {
		root = "."
	}
	page, err := os.ReadFile(filepath.Join(root, "Tandem_Dashboard.html"))
	if err != nil {
		return errors.New("dashboard HTML missing from TANDEM_ASSETS")
	}
	script, err := os.ReadFile(filepath.Join(root, "poc", "dashboard.js"))
	if err != nil {
		return errors.New("dashboard script missing from TANDEM_ASSETS")
	}
	app.origin, app.host, app.secure = origin, parsed.Host, parsed.Scheme == "https"
	app.page, app.script, app.sourceArchive = page, script, os.Getenv("TANDEM_SOURCE_ARCHIVE")
	app.card, cardOrigin = filepath.Join(root, "site", "share.jpg"), origin
	if err := app.expire(startup); err != nil {
		return errors.New("could not run data retention")
	}
	go app.retain(ctx)
	handler := app.routes()
	switch os.Getenv("TANDEM_RATE_LIMIT") {
	case "":
	case "forwarded":
		handler = limitRequests(handler)
	default:
		return errors.New(`TANDEM_RATE_LIMIT must be "forwarded" or unset`)
	}
	server := &http.Server{
		Addr: listen, Handler: handler, ReadHeaderTimeout: 4 * time.Second,
		ReadTimeout: 10 * time.Second, WriteTimeout: 12 * time.Second, IdleTimeout: 30 * time.Second, MaxHeaderBytes: 16 * 1024,
	}
	go func() {
		<-ctx.Done()
		shutdown, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		_ = server.Shutdown(shutdown)
	}()
	log.Printf("Tandem listening on %s", listen)
	if err := server.ListenAndServe(); !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}
