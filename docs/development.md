# Development

[Back to the README](../README.md)

## Build and verify

- Local checks use `python -m unittest discover -s poc -v`. Install the WakaTime CLI to include the dual-receiver transport test.
- Service checks use `cd server && go test -race -v ./...`. Set `TANDEM_TEST_DATABASE_URL` to a disposable PostgreSQL database to exercise auth, sync, grants and concurrent awards. Set `TANDEM_RUN_SCALE=1` to include the reference workload. The suite creates and drops an isolated schema.
- Build the hosted service with `docker build -f server/Dockerfile -t tandem .`. Set `DATABASE_URL`, set `TANDEM_ORIGIN` to your reverse proxy's HTTPS origin, and mount a private persistent journal directory at `TANDEM_DELETION_DIR`. The container runs as UID and GID 65532. It needs read and write access to that directory. Preserve the public `Host` header and expose only the proxy. The image serves its source archive at `/source`.
- Run `python3 server/benchmark/run.py` on a Linux Docker host with OpenSSL to reproduce the reference HTTPS capacity check. It creates and removes disposable containers with synthetic data. [Benchmark runner](../server/benchmark/run.py)
- Run `python3 poc/pilot_replay.py` to compare the recorder and a capped-heartbeat baseline against fixed synthetic work intervals. The replay prints matched, missed, idle, and wrong-project seconds. [Replay runner](../poc/pilot_replay.py)
- The build workflow packages a console recorder for Linux, Windows, and macOS. Use the entire bundle from the same OS and architecture. The recorder offers opt-in sign-in startup. Signing and physical low-spec validation remain release gates. [Build workflow](../.github/workflows/build.yml)
