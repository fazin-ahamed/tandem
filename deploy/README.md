# Host Tandem

[Back to the README](../README.md)

- **Google Cloud Run (the hosted beta):** the scripts in [cloudrun-v3](cloudrun-v3/) deploy the server image and the worker jobs. The guide is kept locally, not in the repository.
- **Any Linux server with Docker:** [v3/compose.yaml](v3/compose.yaml), with [v3/Dockerfile](v3/Dockerfile) and [v3/Caddyfile](v3/Caddyfile).
- **The landing page:** `proxies.Dockerfile`, with `nginx.conf` or `Caddyfile`, serves `site/`.

Use synthetic accounts and activity until the data policy, age and privacy safeguards and capacity are approved. Settings are listed in the [build record](../docs/v3-build.md).
