# Contributing to Tandem

Bug reports and pull requests are welcome.

## Report a bug

Open an issue with your operating system, the tool you were using, what you expected and what Tandem recorded. The output of `tandem doctor` helps. Check it for folder names or other details you'd rather not share before you paste it. Never paste your dashboard link, editor code or device key.

## Run the checks

You need Rust 1.90 or later, Node.js 22 and pnpm.

```sh
cargo test --locked                           # engine, recorder, server, research
node --test apps/vscode-extension/test_extension.cjs   # VS Code extension
(cd apps/dashboard && pnpm check && pnpm test)         # dashboard
```

The server tests run only when `TANDEM_TEST_DATABASE_URL` points to a disposable PostgreSQL database. [Development](docs/development.md) has the rest.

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
