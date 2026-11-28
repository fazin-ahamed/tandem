# Contributing to Tandem

Bug reports and pull requests are welcome.

## Report a bug

Open an issue with your operating system, the tool you were using, what you expected and what Tandem recorded. The output of `tandem doctor` helps. Check it for folder names or other details you'd rather not share before you paste it. Never paste your dashboard link, editor code or device key.

## Run the checks

You need Python 3.10 or later and Node.js 22. The service needs Go 1.26.

```sh
python3 -m unittest discover -s poc -v        # recorder and setup
node --test poc/vscode/test_extension.cjs     # VS Code extension
(cd server && go test ./...)                  # sync and review service
python3 poc/pilot_replay.py                   # counted time against fixed synthetic work
```

Database tests for the service run only when `TANGLE_TEST_DATABASE_URL` points to a disposable PostgreSQL database. [Development](docs/development.md) has the rest, and [the Ply README](ply/README.md) covers the research prototype.

Use temporary folders and made-up activity in tests. The setup tests use a throwaway home folder, so they leave your real settings alone.

## Change how time counts

These rules decide what goes into someone's total, so every change needs evidence.

- Add a test that shows the seconds before and after your change.
- Run the pilot replay and explain any difference in its output.
- Keep agent-only time at zero.
- Keep prompt text, reply text, code and keystrokes out of everything the recorder receives or stores.
- Update the [recorder guide](poc/README.md#interpret-the-report) and the rules table in the [README](README.md#the-rules).

## Add a tool

Add its connection in `poc/tandem_setup.py`, with any plugin under `poc/adapters/`, and cover it in `poc/test_setup.py`. Say in your pull request whether you ran it against the real tool, and which version.

## License

Contributions are released under the [GNU AGPLv3](LICENSE), the same license as the project.
