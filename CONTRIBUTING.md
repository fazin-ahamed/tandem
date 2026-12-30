# Contributing to Tandem

Bug reports and pull requests are welcome.

## Report a bug

Open an issue with your operating system, the tool you were using, what you expected and what Tandem recorded. The output of `tandem doctor` helps. Check it for folder names or other details you'd rather not share before you paste it. Never paste your dashboard link, editor code or device key.

## Run the checks

Use Rust 1.90 or later, Node.js 22 and pnpm 11. CI checks formatting with Rust 1.99.1. Point both database variables at a disposable PostgreSQL instance where the test user can create databases.

```sh
docker run -d --rm --name tandem-test -e POSTGRES_PASSWORD=test -p 127.0.0.1:55439:5432 postgres:17-alpine
export DATABASE_URL=postgres://postgres:test@127.0.0.1:55439/postgres
export TANDEM_TEST_DATABASE_URL="$DATABASE_URL?sslmode=disable"
cargo +1.99.1 fmt --all --check
cargo test --locked
python3 -m unittest discover -s research
docker stop tandem-test
```

To run the API, keep the database running and use `cargo run -p tandem-server -- serve`. See [hosting](deploy/README.md) for sign-in and configuration.

| Change | Checks |
| --- | --- |
| Dashboard | In `apps/dashboard`, run `pnpm install --frozen-lockfile`, then `pnpm check && pnpm test && pnpm build && pnpm test:browser`. Install Chromium with `pnpm exec playwright install chromium` if needed. |
| API | Run `pnpm api` in `apps/dashboard` and commit both generated files. Run `pnpm install && pnpm test` in `sdk/typescript`. |
| Landing page | Edit the files in [`site/`](site/) by hand. There is no build step. Raise the `?v=` numbers in the HTML when a script or stylesheet changes. |
| Desktop app | In `apps/desktop`, run `cargo fmt --check && cargo clippy --locked && cargo test --locked`. It has its own lockfile and pins Rust 1.101.0, which gpui needs. Releases ship it as `tandem-tray`. The older app in `apps/recorder` is no longer shipped. |
| Browser extension | In `apps/browser-extension`, run `pnpm install && pnpm typecheck && pnpm test && pnpm build`. |
| VS Code | Run `node --test apps/vscode-extension/test_extension.cjs`. When `extension.cjs` changes, run `npx @vscode/vsce package --no-dependencies` in `apps/vscode-extension`. The recorder embeds the VSIX. |

See the [build workflow](.github/workflows/build.yml) for CI and the [packaging guide](packaging/README.md) for releases.

Use temporary folders and made-up activity in tests. The setup tests use a throwaway home folder, so they leave your real settings alone.

## Change how time counts

These rules decide what goes into someone's total, so every change needs evidence.

- Add a test that shows the seconds before and after your change.
- Run `cargo test -p tandem-engine` and explain any change to the reference or acceptance tests.
- Keep agent-only time at zero.
- Keep prompt text, reply text, code and keystrokes out of everything the recorder receives or stores.
- Update the [policy files](policies/) and the [productive struggle guide](docs/productive-struggle.md).

## Add a tool

Add its connection in `crates/daemon/src/setup.rs`, with any plugin under `apps/adapters/`, and cover it in `crates/daemon/tests`. Say in your pull request whether you ran it against the real tool, and which version.

## License

Contributions are released under the [GNU AGPLv3](LICENSE), the same license as the project.
