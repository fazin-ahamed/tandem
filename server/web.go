// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"bytes"
	"context"
	_ "embed"
	"errors"
	"html/template"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

const sessionAge = 7 * 24 * time.Hour

//go:embed pages.html
var pages string

// cardOrigin is the service's public address. Link previews need the full address of their image.
var cardOrigin string

var site = template.Must(template.New("site").Funcs(template.FuncMap{"duration": duration, "origin": func() string { return cardOrigin }}).Parse(pages))
var repositoryPattern = regexp.MustCompile(`^https://github\.com/[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9._-]{1,100}$`)

type application struct {
	db              *pgxpool.Pool
	origin, host    string
	secure          bool
	page, script    []byte
	sourceArchive   string
	card            string
	journal         deletionJournal
	journalID       string
	githubTransport http.RoundTripper
}

type member struct {
	ID     int64
	Handle string
	Public bool
}

type project struct{ ID, Label, Repository string }
type device struct {
	ID    int64
	Label string
}

type settingsPage struct {
	Member   member
	Projects []project
	Devices  []device
	NewToken string
	PairCode string
}

func (a *application) routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /{$}", a.dashboard)
	mux.HandleFunc("GET /poc/dashboard.js", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/javascript; charset=utf-8")
		_, _ = w.Write(a.script)
	})
	mux.HandleFunc("GET /login", func(w http.ResponseWriter, _ *http.Request) { render(w, "login", nil) })
	mux.HandleFunc("POST /login", a.login)
	mux.HandleFunc("POST /logout", a.logout)
	mux.HandleFunc("GET /settings", a.settings)
	mux.HandleFunc("POST /settings", a.changeSettings)
	mux.HandleFunc("GET /p/{handle}", a.profile)
	mux.HandleFunc("GET /submissions", a.submissions)
	mux.HandleFunc("POST /submissions", a.freezeSubmission)
	mux.HandleFunc("GET /submissions/{id}", a.viewSubmission)
	mux.HandleFunc("GET /submissions/{id}/evidence", a.evidenceManifest)
	mux.HandleFunc("GET /submissions/{id}/unattended", a.runsManifest)
	mux.HandleFunc("POST /submissions/{id}", a.changeSubmission)
	mux.HandleFunc("GET /v1/dashboard/week", a.dashboardWeek)
	mux.HandleFunc("GET /v1/claims", a.openClaims)
	mux.HandleFunc("POST /v1/claims/{id}/evidence", a.deviceEvidence)
	mux.HandleFunc("POST /v1/sync", a.ingest)
	mux.HandleFunc("GET /v1/pairing", a.previewPairing)
	mux.HandleFunc("POST /v1/pairing", a.redeemPairing)
	mux.HandleFunc("GET /share.jpg", func(w http.ResponseWriter, r *http.Request) { http.ServeFile(w, r, a.card) })
	mux.HandleFunc("GET /source", func(w http.ResponseWriter, r *http.Request) {
		if a.sourceArchive == "" {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Disposition", `attachment; filename="tandem-source.tar.gz"`)
		http.ServeFile(w, r, a.sourceArchive)
	})
	mux.HandleFunc("GET /healthz", func(w http.ResponseWriter, r *http.Request) {
		if a.db.Ping(r.Context()) != nil {
			http.Error(w, "Unavailable", http.StatusServiceUnavailable)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	})
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		// Same-origin form posts must carry a non-opaque Origin. External links get no referrer.
		w.Header().Set("Referrer-Policy", "same-origin")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		w.Header().Set("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; font-src data:; img-src data:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'")
		if r.Host != a.host {
			http.Error(w, "Unrecognized host", http.StatusBadRequest)
			return
		}
		if a.secure {
			w.Header().Set("Strict-Transport-Security", "max-age=31536000")
		}
		if r.Method == http.MethodPost && r.URL.Path != "/v1/sync" && r.URL.Path != "/v1/pairing" &&
			!strings.HasPrefix(r.URL.Path, "/v1/claims/") && r.Header.Get("Origin") != a.origin {
			http.Error(w, "Unexpected request origin", http.StatusForbidden)
			return
		}
		ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
		defer cancel()
		mux.ServeHTTP(w, r.WithContext(ctx))
	})
}

func render(w http.ResponseWriter, page string, data any) {
	var contents bytes.Buffer
	if err := site.ExecuteTemplate(&contents, page, data); err != nil {
		http.Error(w, "Page unavailable", http.StatusInternalServerError)
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	_, _ = contents.WriteTo(w)
}

func (a *application) cookieName() string {
	if a.secure {
		return "__Host-tandem_session"
	}
	return "tandem_local_session"
}

func (a *application) setSession(w http.ResponseWriter, value string, age int) {
	http.SetCookie(w, &http.Cookie{
		Name: a.cookieName(), Value: value, Path: "/", MaxAge: age, HttpOnly: true,
		Secure: a.secure, SameSite: http.SameSiteStrictMode,
	})
}

func (a *application) identify(r *http.Request) (member, error) {
	var owner member
	cookie, err := r.Cookie(a.cookieName())
	if err != nil || !secretPattern.MatchString(cookie.Value) {
		return owner, pgx.ErrNoRows
	}
	err = a.db.QueryRow(r.Context(), `SELECT m.id, m.handle, m.public FROM sessions s JOIN members m ON m.id=s.member_id
		WHERE s.digest=$1 AND s.expires_at > now()`, digest(cookie.Value)).Scan(&owner.ID, &owner.Handle, &owner.Public)
	return owner, err
}

func (a *application) requireAccount(w http.ResponseWriter, r *http.Request) (member, bool) {
	owner, err := a.identify(r)
	if errors.Is(err, pgx.ErrNoRows) {
		http.Redirect(w, r, "/login", http.StatusSeeOther)
	} else if err != nil {
		http.Error(w, "Account unavailable", http.StatusServiceUnavailable)
	}
	return owner, err == nil
}

func readForm(w http.ResponseWriter, r *http.Request) bool {
	r.Body = http.MaxBytesReader(w, r.Body, 16*1024)
	if err := r.ParseForm(); err != nil {
		http.Error(w, "Invalid form", http.StatusBadRequest)
		return false
	}
	return true
}

func (a *application) login(w http.ResponseWriter, r *http.Request) {
	if !readForm(w, r) {
		return
	}
	code := strings.TrimSpace(r.PostForm.Get("code"))
	if !secretPattern.MatchString(code) {
		http.Error(w, "Invalid or expired login code", http.StatusUnauthorized)
		return
	}
	session := secret()
	result, err := a.db.Exec(r.Context(), `WITH consumed AS (
		DELETE FROM login_codes WHERE digest=$1 AND expires_at > now() RETURNING member_id
	) INSERT INTO sessions (digest, member_id, expires_at) SELECT $2, member_id, now() + interval '7 days' FROM consumed`, digest(code), digest(session))
	if err != nil {
		http.Error(w, "Login unavailable", http.StatusServiceUnavailable)
		return
	}
	if result.RowsAffected() == 0 {
		http.Error(w, "Invalid or expired login code", http.StatusUnauthorized)
		return
	}
	a.setSession(w, session, int(sessionAge.Seconds()))
	http.Redirect(w, r, "/", http.StatusSeeOther)
}

func (a *application) logout(w http.ResponseWriter, r *http.Request) {
	if cookie, err := r.Cookie(a.cookieName()); err == nil {
		if _, err := a.db.Exec(r.Context(), `DELETE FROM sessions WHERE digest=$1`, digest(cookie.Value)); err != nil {
			http.Error(w, "Sign-out unavailable", http.StatusServiceUnavailable)
			return
		}
	}
	a.setSession(w, "", -1)
	http.Redirect(w, r, "/login", http.StatusSeeOther)
}

func (a *application) dashboard(w http.ResponseWriter, r *http.Request) {
	if _, ok := a.requireAccount(w, r); !ok {
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	mode := `<html lang="en" data-mode="account">`
	if a.sourceArchive != "" {
		mode = `<html lang="en" data-mode="account" data-source="available">`
	}
	_, _ = w.Write(bytes.Replace(a.page, []byte(`<html lang="en">`), []byte(mode), 1))
}

func (a *application) settings(w http.ResponseWriter, r *http.Request) {
	if owner, ok := a.requireAccount(w, r); ok {
		a.renderSettings(w, r, owner, "", "")
	}
}

func (a *application) renderSettings(w http.ResponseWriter, r *http.Request, owner member, token, code string) {
	data := settingsPage{Member: owner, NewToken: token, PairCode: code}
	ctx := r.Context()
	projects, err := a.db.Query(ctx, `SELECT id::text, label, repository FROM projects WHERE member_id=$1 ORDER BY label`, owner.ID)
	if err == nil {
		data.Projects, err = pgx.CollectRows(projects, pgx.RowToStructByPos[project])
	}
	if err != nil {
		http.Error(w, "Projects unavailable", http.StatusServiceUnavailable)
		return
	}
	devices, err := a.db.Query(ctx, `SELECT id, label FROM devices WHERE member_id=$1 AND revoked_at IS NULL ORDER BY id`, owner.ID)
	if err == nil {
		data.Devices, err = pgx.CollectRows(devices, pgx.RowToStructByPos[device])
	}
	if err != nil {
		http.Error(w, "Devices unavailable", http.StatusServiceUnavailable)
		return
	}
	render(w, "settings", data)
}

func validLabel(label string) bool {
	return utf8.ValidString(label) && utf8.RuneCountInString(label) <= 80 && label != "" &&
		strings.IndexFunc(label, unicode.IsControl) < 0
}

func (a *application) changeSettings(w http.ResponseWriter, r *http.Request) {
	owner, ok := a.requireAccount(w, r)
	if !ok || !readForm(w, r) {
		return
	}
	ctx := r.Context()
	label := strings.TrimSpace(r.PostForm.Get("label"))
	var err error
	switch r.PostForm.Get("action") {
	case "visibility":
		_, err = a.db.Exec(ctx, `UPDATE members SET public=$1 WHERE id=$2`, r.PostForm.Get("public") == "yes", owner.ID)
	case "project":
		repository := strings.TrimSpace(r.PostForm.Get("repository"))
		if !validLabel(label) || repository != "" && !repositoryPattern.MatchString(repository) {
			http.Error(w, "Enter a valid project name and optional GitHub repository URL", http.StatusBadRequest)
			return
		}
		_, err = a.db.Exec(ctx, `INSERT INTO projects (member_id, label, repository) VALUES ($1,$2,$3)
			ON CONFLICT (member_id, label) DO UPDATE SET repository=excluded.repository`, owner.ID, label, repository)
	case "device":
		if !validLabel(label) {
			http.Error(w, "Enter a device name", http.StatusBadRequest)
			return
		}
		token := secret()
		err = a.addDevice(ctx, owner.ID, label, token)
		if err == nil {
			a.renderSettings(w, r, owner, token, "")
			return
		}
		if errors.Is(err, errDeviceLimit) {
			http.Error(w, "Revoke a device before adding another", http.StatusConflict)
			return
		}
	case "pair-code":
		if !validLabel(label) {
			http.Error(w, "Enter a device name", http.StatusBadRequest)
			return
		}
		code := secret()
		_, err = a.db.Exec(ctx, `INSERT INTO pairing_codes (member_id,digest,expires_at,label)
			VALUES ($1,$2,now()+interval '10 minutes',$3) ON CONFLICT (member_id) DO UPDATE
			SET digest=excluded.digest, expires_at=excluded.expires_at, label=excluded.label, redeemed_digest=NULL`, owner.ID, digest(code), label)
		if err == nil {
			a.renderSettings(w, r, owner, "", a.origin+" "+code)
			return
		}
	case "revoke":
		id, parseErr := strconv.ParseInt(r.PostForm.Get("device"), 10, 64)
		if parseErr != nil || id < 1 {
			http.Error(w, "Invalid device", http.StatusBadRequest)
			return
		}
		_, err = a.db.Exec(ctx, `UPDATE devices SET revoked_at=now() WHERE id=$1 AND member_id=$2 AND revoked_at IS NULL`, id, owner.ID)
	case "delete":
		if r.PostForm.Get("confirm") != owner.Handle {
			http.Error(w, "Enter your handle to confirm account deletion", http.StatusBadRequest)
			return
		}
		err = a.deleteMember(ctx, owner.ID)
		if err == nil {
			a.setSession(w, "", -1)
			http.Redirect(w, r, "/login", http.StatusSeeOther)
			return
		}
	default:
		http.Error(w, "Invalid action", http.StatusBadRequest)
		return
	}
	if err != nil {
		http.Error(w, "Could not save settings", http.StatusServiceUnavailable)
		return
	}
	http.Redirect(w, r, "/settings", http.StatusSeeOther)
}

var errDeviceLimit = errors.New("device limit")

func (a *application) addDevice(ctx context.Context, owner int64, label, token string) error {
	tx, err := a.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var locked int64
	if err := tx.QueryRow(ctx, `SELECT id FROM members WHERE id=$1 FOR UPDATE`, owner).Scan(&locked); err != nil {
		return err
	}
	if err := insertDevice(ctx, tx, owner, label, digest(token), nil); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func insertDevice(ctx context.Context, tx pgx.Tx, owner int64, label string, key []byte, projects []string) error {
	result, err := tx.Exec(ctx, `INSERT INTO devices (member_id, digest, label, project_scope)
		SELECT $1,$2,$3,$4::text[]::uuid[] WHERE (SELECT count(*) FROM devices WHERE member_id=$1 AND revoked_at IS NULL) < 10`, owner, key, label, projects)
	if err != nil {
		return err
	}
	if result.RowsAffected() == 0 {
		return errDeviceLimit
	}
	return nil
}

func (a *application) profile(w http.ResponseWriter, r *http.Request) {
	handle := r.PathValue("handle")
	if !handlePattern.MatchString(handle) {
		http.NotFound(w, r)
		return
	}
	var found string
	err := a.db.QueryRow(r.Context(), `SELECT handle FROM members WHERE handle=$1 AND public`, handle).Scan(&found)
	if errors.Is(err, pgx.ErrNoRows) {
		http.NotFound(w, r)
		return
	}
	if err != nil {
		http.Error(w, "Profile unavailable", http.StatusServiceUnavailable)
		return
	}
	render(w, "profile", found)
}
