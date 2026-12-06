# Development

[Back to the README](../README.md)

## Build and verify

- Rust: `cargo test --locked`. The server tests need a disposable PostgreSQL 17: set `DATABASE_URL` and `TANDEM_TEST_DATABASE_URL` to it, for example `docker run -d --rm -e POSTGRES_PASSWORD=test -p 127.0.0.1:55439:5432 postgres:17-alpine`. Format with the toolchain CI pins: `cargo +1.99.1 fmt --all --check`.
- Dashboard: `cd apps/dashboard && pnpm install && pnpm check && pnpm test && pnpm build`. After changing an API route, run `pnpm api` to regenerate `openapi.json` and `src/lib/api/schema.d.ts`. `pnpm test:browser` runs the Playwright checks.
- SDK: `cd sdk/typescript && pnpm install && pnpm test`.
- Browser extension: `cd apps/browser-extension && pnpm install && pnpm typecheck && pnpm test && pnpm build`.
- VS Code extension: `node --test apps/vscode-extension/test_extension.cjs`. The recorder embeds the packaged `apps/vscode-extension/tandem-recorder.vsix`, so repackage it (`npx @vscode/vsce package --no-dependencies`) when `extension.cjs` changes.
- Run the server locally: `cargo run -p tandem-server -- serve`, with `DATABASE_URL` set. See [the build record](v3-build.md) for every setting.
- The build workflow runs all of the above, a Docker build of the server image, dependency and licence checks, and a secret scan.
- Release: tag `v3.X.Y`. The release workflow builds the recorder for five targets and drafts the GitHub release. See [packaging](../packaging/README.md).

## Where things are

See [the README](../README.md#repository) for the layout and [the build record](v3-build.md) for what each stage covers and what is untested.
