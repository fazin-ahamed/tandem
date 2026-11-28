#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Run the reference capacity check in a private Docker network."""

from datetime import datetime, timezone
import os
from pathlib import Path
from secrets import token_urlsafe
import subprocess
from tempfile import TemporaryDirectory
from threading import Event, Thread
import time
from uuid import uuid4

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
POSTGRES = "postgres:17-alpine"
PROXY = "nginx:1.28-alpine"
K6 = "grafana/k6:1.5.0"


def command(*args, **kwargs):
    return subprocess.run(args, check=True, timeout=180, **kwargs)


def output(*args):
    return command(*args, capture_output=True, text=True).stdout.strip()


def main():
    suffix = uuid4().hex[:10]
    network = "tangle-reference-" + suffix
    app, db, ingress, load = (f"{network}-{kind}" for kind in ("app", "db", "ingress", "load"))
    image = f"{network}:local"
    # Fixture-only credential. The database has no host port or public network.
    password = token_urlsafe(24)
    base = int(time.time()) // 86400 * 86400 - 24 * 86400

    def sql(query, database="postgres"):
        return output("docker", "exec", db, "psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-U", "postgres",
                      "-d", database, "-c", query)

    def wait_ready(*args):
        deadline = time.monotonic() + 25
        while subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5).returncode:
            if time.monotonic() >= deadline:
                raise RuntimeError(f"Timed out waiting for {args[2]}")
            time.sleep(.3)

    with TemporaryDirectory(prefix="tangle-reference-") as temporary:
        fixtures = Path(temporary)
        command("openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-noenc", "-days", "1", "-subj", "/CN=ingress", "-addext", "subjectAltName=DNS:ingress",
                "-keyout", str(fixtures / "tls.key"), "-out", str(fixtures / "tls.crt"), capture_output=True)
        (fixtures / "nginx.conf").write_bytes((HERE.parent / "ingress.conf").read_bytes())
        for script in ("ingress.js", "load.js"):
            (fixtures / script).write_bytes((HERE / script).read_bytes())
        try:
            command("docker", "build", "-f", str(ROOT / "server/Dockerfile"), "-t", image, str(ROOT))
            command("docker", "network", "create", "--internal", network, stdout=subprocess.DEVNULL)
            command("docker", "run", "-d", "--name", db, "--network", network, "--network-alias", "db",
                    "--cpus=2", "--memory=1g", "--memory-swap=1g", "--shm-size=256m",
                    "-e", "POSTGRES_PASSWORD", POSTGRES, "-c", "shared_buffers=256MB",
                    env={**os.environ, "POSTGRES_PASSWORD": password}, stdout=subprocess.DEVNULL)
            wait_ready("docker", "exec", db, "pg_isready", "-h", "127.0.0.1", "-U", "postgres")
            command("docker", "run", "-d", "--name", app, "--network", network, "--network-alias", "app",
                    "--cpus=2", "--memory=512m", "--memory-swap=512m", "--tmpfs",
                    "/journal:uid=65532,gid=65532,mode=0700", "-e", "DATABASE_URL",
                    "-e", "TANGLE_DELETION_DIR=/journal", "-e", "TANGLE_ORIGIN=https://ingress:8443",
                    "-e", "GOMEMLIMIT=384MiB", image,
                    env={**os.environ, "DATABASE_URL": f"postgres://postgres:{password}@db/postgres?sslmode=disable&pool_max_conns=16"},
                    stdout=subprocess.DEVNULL)
            deadline = time.monotonic() + 20
            while sql("SELECT to_regclass('deletion_journal')") != "deletion_journal":
                if time.monotonic() >= deadline:
                    raise RuntimeError("Tangle did not initialize PostgreSQL.")
                time.sleep(.3)
            with (HERE / "reference.sql").open() as seed:
                command("docker", "exec", "-i", db, "psql", "-Xq", "-v", "ON_ERROR_STOP=1",
                        "-v", f"base_day={base}", "-U", "postgres", stdin=seed)
            (fixtures / "projects.csv").write_text(sql("""SELECT p.id || ',' || coalesce(s.id::text,'')
                FROM projects p LEFT JOIN submissions s ON s.project=p.id ORDER BY p.member_id""") + "\n")
            mount = f"{fixtures}:/fixtures:ro,z"
            command("docker", "run", "-d", "--name", ingress, "--network", network, "--network-alias", "ingress",
                    "--cpus=1", "--memory=128m", "--memory-swap=128m", "-v", mount,
                    "--tmpfs", "/var/cache/nginx:rw,size=64m", "-v", f"{fixtures}:/etc/nginx/tangle:ro,z", PROXY,
                    "nginx", "-c", "/fixtures/nginx.conf", "-g", "daemon off;", stdout=subprocess.DEVNULL)
            wait_ready("docker", "exec", ingress, "wget", "--no-check-certificate", "-qO", "-", "https://ingress:8443/healthz")

            command("docker", "run", "--rm", "--name", load, "--network", network,
                    "--user", f"{os.getuid()}:{os.getgid()}", "-v", mount,
                    "-e", "SSL_CERT_FILE=/fixtures/tls.crt", K6,
                    "run", "--quiet", "/fixtures/ingress.js")
            log = command("docker", "logs", ingress, capture_output=True)
            assert b"tangle-ingress-fixture-private" not in log.stdout + log.stderr

            def totals(database="postgres"):
                return sql("""SELECT (SELECT count(*) FROM members),count(*),sum(end_s-start_s),
                    (SELECT count(*) FROM submissions),(SELECT count(*) FROM sample_evidence) FROM intervals""",
                           database)

            expected = "15488|1486848|395132400|2000|8000"
            assert totals() == expected, totals()
            print("Start", datetime.now(timezone.utc).isoformat(), "users|intervals|seconds|claims|samples", expected, flush=True)
            print("Initial database bytes:", sql("SELECT pg_database_size(current_database())"), flush=True)

            for label, rate, duration, revision, reconnect in (
                    ("sustained", 200, "60s", 2, 0), ("reconnect", 800, "60s", 3, 1)):
                before = sql("SELECT pg_current_wal_insert_lsn()")
                stop = Event()
                samples = []

                def sample():
                    while not stop.is_set():
                        reading = output("docker", "stats", "--no-stream", "--format",
                                         "{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}", app, db, ingress)
                        samples.extend(reading.splitlines())
                        stop.wait(2)

                observer = Thread(target=sample)
                observer.start()
                try:
                    print(f"Run {label}: target {rate}/s for {duration}", flush=True)
                    command("docker", "run", "--rm", "--name", load, "--network", network,
                            "--user", f"{os.getuid()}:{os.getgid()}",
                            "-v", mount, "-e", "SSL_CERT_FILE=/fixtures/tls.crt", "-e", f"BASE_DAY={base}",
                            "-e", f"RATE={rate}", "-e", f"DURATION={duration}", "-e", f"REVISION={revision}",
                            "-e", f"RECONNECT={reconnect}", K6, "run", "--quiet", "/fixtures/load.js")
                finally:
                    stop.set()
                    observer.join()
                    for service in (app, db, ingress):
                        rows = [row for row in samples if row.startswith(service + "|")]
                        if rows:
                            peak = max(rows, key=lambda row: float(row.split("|")[1].rstrip("%")))
                            print("Peak sampled CPU and concurrent memory", peak, flush=True)
                if not all(any(row.startswith(service + "|") for row in samples) for service in (app, db, ingress)):
                    raise RuntimeError("Incomplete container resource measurements.")
                wal = sql(f"SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(), '{before}'::pg_lsn)")
                print(f"{label} WAL bytes: {wal}", flush=True)
            assert totals() == expected, totals()
            replacements = sql("SELECT count(*) FILTER (WHERE revision=2),count(*) FILTER (WHERE revision=3) FROM sync_days")
            assert replacements == "2400|9600", replacements
            print("Final database bytes:", sql("SELECT pg_database_size(current_database())"), flush=True)
            backup = fixtures / "reference.dump"
            with backup.open("wb") as dump:
                command("docker", "exec", db, "pg_dump", "-Fc", "-U", "postgres", "postgres", stdout=dump)
            print("Compressed logical backup bytes:", backup.stat().st_size, flush=True)
            sql("CREATE DATABASE restored")
            start = time.monotonic()
            with backup.open("rb") as dump:
                command("docker", "exec", "-i", db, "pg_restore", "--exit-on-error", "-U", "postgres",
                        "-d", "restored", stdin=dump)
            assert totals("restored") == expected
            print(f"Logical backup restored in {time.monotonic() - start:.1f}s with matching totals.", flush=True)
        finally:
            for name in (load, ingress, app, db):
                subprocess.run(["docker", "rm", "-fv", name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            subprocess.run(["docker", "network", "rm", network], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            subprocess.run(["docker", "image", "rm", image], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


if __name__ == "__main__":
    main()
