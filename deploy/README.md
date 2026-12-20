# Host Tandem

[Hack Club Nest](nest/README.md) runs the hosted deployment. The [release workflow](../.github/workflows/nest.yml) builds the API, dashboard, landing page and model bundle from `main`. Follow the Nest guide for publishing, verification, backups and rollback.

## Docker

For a separate Linux host, point your domain at the server and export `TANDEM_HOST` and a strong `POSTGRES_PASSWORD`. Run from the repository root.

```sh
docker compose -f deploy/v3/compose.yaml up -d
```

The [Compose file](v3/compose.yaml) configures PostgreSQL, the [server](v3/Dockerfile) and [Caddy](v3/Caddyfile). The [landing page](../apps/site/README.md) ships separately with `proxies.Dockerfile`. Test using synthetic accounts before accepting real activity. See [privacy](../PRIVACY.md) and [capacity](../docs/capacity.md).

## Sign-in

Hack Club sign-in requires both `TANDEM_HACKCLUB_CLIENT_ID` and `TANDEM_HACKCLUB_CLIENT_SECRET`. Keep the secret outside Git. Register `https://YOUR_HOST/api/v1/auth/hackclub/callback` and enable `openid`, `verification_status`, `profile` and `slack_id`. Restart the server after changing credentials.

The issuer defaults to `https://auth.hackclub.com`. Set `TANDEM_SLACK_PROFILES` to an empty string to disable Slack profile lookups. With no provider credentials, use sign-in codes. Run `tandem-server invite --help` for options. When Hack Club sign-in is enabled, the code form remains available at `/login?with=code`.

See `tandem-server --help`, `tandem-server serve --help` and the [model settings](../docs/model-pipeline.md#serving-it) for the remaining options.
