# Ply evidence engine

Rust implementation of receipts, deterministic credit, selective calibration, audits and the local service. All current evaluation fixtures are synthetic. Phase 0 remains unpassed.

## Build and test

```sh
OPENSSL_NO_VENDOR=1 cargo test --locked --manifest-path ply/Cargo.toml
OPENSSL_NO_VENDOR=1 cargo test --locked --manifest-path ply-redteam/Cargo.toml
OPENSSL_NO_VENDOR=1 cargo build --locked --release --manifest-path ply/Cargo.toml --bin ply --bin ply_bench
```

The integration test needs a disposable PostgreSQL instance:

```sh
docker run --rm --name ply-synthetic-pg -e POSTGRES_PASSWORD=synthetic-only -p 127.0.0.1:55432:5432 postgres:17-alpine
PLY_TEST_DATABASE_URL='postgres://postgres:synthetic-only@127.0.0.1:55432/postgres?sslmode=disable' cargo test --manifest-path ply/Cargo.toml --test server
```

## CLI

```sh
ply keygen KEY_ID OUTPUT.json
ply sign-batch UNSIGNED_BATCH.json DEVICE_SECRET.json OUTPUT.json
ply explain-upload BATCH.json
ply verify ARTIFACT.json DEVICE_PUBLIC_KEY SERVER_PUBLIC_KEY WITNESS_PUBLIC_KEY
ply replay WINDOWS.json CONTEXT.json CONFIG.json [EXPECTED.json]
ply checkpoint ROOTS.json DAY SERVER_SECRET.json WITNESS_SECRET.json OUTPUT.json
ply audit-open STORED.json REQUEST.json KEY_HEX OUTPUT.json NOW
ply audit-verify COMMITMENT.json OPENING.json
ply serve DATABASE_URL BOOTSTRAP_TOKEN UI_ORIGIN ADDRESS SERVER_SECRET.json
```

`verify` requires a signed checkpoint and inclusion proof. `replay` emits exact JSON bytes without a trailing newline. `audit-open` decrypts locally and never sends the key or plaintext to the browser.

## Service

The service binds loopback only. Put it behind the configured HTTPS reverse proxy in production. It uses Postgres for accounts, device-key history, batch chains, claims, public opt-in aggregates and assigned audits. UI origins must be HTTPS, except loopback development. Ordinary account provisioning uses the bootstrap token. Reviewer provisioning is a separate `POST /v1/admin/reviewers` operation requiring the independent `PLY_ADMIN_TOKEN` secret. Remote PostgreSQL connections require `sslmode=require`, `verify-ca` or `verify-full` with the vendored TLS connector; loopback development can use plaintext.

The static GNU build is PIE and has no runtime library dependency for numeric-IP service URLs and offline work. Static glibc still has DNS/NSS caveats: hostname resolution can require matching shared libraries. Use numeric-IP development URLs and document or replace this with musl before broad deployment. Windows and macOS builds and physical low-spec tests remain release work.

## Synthetic measurements

- `docs/redteam-report.json`: 100 scenarios per tier with honest controls and Wilson intervals.
- `docs/resource-report.json`: credit-only p50, p95, CPU, RSS and payload sizes with a checksum and trivial control.
- `docs/cost.md`: conditional 10,000-user arithmetic, not measured capacity.

Do not use these as recovery, real fraud-yield, calibration, low-spec or production-security claims.
