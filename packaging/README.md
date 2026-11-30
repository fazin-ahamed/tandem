# Packaging the Tandem recorder

This folder has the installers for the recorder (`tandem`, from `crates/daemon`). The release workflow in `.github/workflows/release.yml` builds the archives and drafts the GitHub release.

**There is no v3 release yet.** Until a `v3.*` release is published, the installers have nothing to download and fail with a message saying so. Build the recorder from source instead: `cargo install --path crates/daemon`.

The binaries are **not code-signed and not notarized**. macOS and Windows will warn when you run them, and the checksums and attestations below are the only checks on what you download.

| File | What it is |
| --- | --- |
| `install.sh` | Installer for Linux and macOS (POSIX sh) |
| `install.ps1` | Installer for Windows x86_64 (Windows PowerShell 5.1 or PowerShell 7) |
| `test-install.sh` | Tests `install.sh` against a local HTTP server, with a throwaway HOME |

## Installing

Each release has these assets: `tandem-recorder-<target>.tar.gz` (Linux and macOS), `tandem-recorder-x86_64-pc-windows-msvc.zip`, `SHA256SUMS`, `install.sh` and `install.ps1`.

Linux and macOS. Download the installer from the release, read it, then run it. Don't pipe it into a shell.

```sh
curl -fsSLO https://github.com/fazin-ahamed/tandem/releases/download/v3.X.Y/install.sh
less install.sh
sh install.sh
```

Windows, in PowerShell:

```powershell
Invoke-WebRequest https://github.com/fazin-ahamed/tandem/releases/download/v3.X.Y/install.ps1 -OutFile install.ps1
powershell -ExecutionPolicy Bypass -File install.ps1
```

`v3.X.Y` is the release tag. Without `TANDEM_VERSION`, the installer takes the latest published release, which can change. Pin a version to keep it fixed:

```sh
TANDEM_VERSION=v3.X.Y sh install.sh
```

What the installer does:

- Detects the system and CPU. Supported: Linux and macOS on x86_64 and arm64, Windows on x86_64. Anything else is refused.
- Downloads the matching archive and `SHA256SUMS` over https. Redirects must stay on https.
- Checks the archive's SHA-256 against `SHA256SUMS`. On a mismatch, or if the archive is missing or malformed, it installs nothing.
- Checks the archive holds only `tandem` and three documents, and that `tandem --version` runs. Only then does it install.
- Linux and macOS: copies `tandem` to `~/.local/bin` and the license, notices and README to `~/.local/share/doc/tandem-recorder`. Windows: copies to `%LOCALAPPDATA%\Programs\Tandem\bin` and `...\doc`.
- Needs no sudo and no administrator rights. Refuses to run as root.
- Does not edit shell profiles or PATH. If the install folder isn't on PATH, it prints the line to add.
- Does not run `tandem setup`. It prints the next command: `tandem setup --dry-run`, then `tandem setup`.

Environment variables:

| Variable | Meaning |
| --- | --- |
| `TANDEM_VERSION` | A tag such as `v3.1.0`. Unset means the latest release. |
| `TANDEM_RELEASE_BASE` | A folder with the archive and `SHA256SUMS`, used instead of GitHub. Only `https://`, or `http://` on `localhost` or `127.0.0.1` (the tests use this). Other `http://` values are refused. |

If the Python recorder is installed, run its uninstall first. Both recorders would replace each other's hooks. See `crates/daemon/README.md`.

`tandem --version` prints the crate version, `0.1.0`, for every release. The tag is the release name only.

## Verifying a download

Checksum, after downloading the archive and `SHA256SUMS` yourself:

```sh
sha256sum -c SHA256SUMS --ignore-missing          # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing      # macOS
```

```powershell
(Get-FileHash -Algorithm SHA256 tandem-recorder-x86_64-pc-windows-msvc.zip).Hash
# compare with the line for that file in SHA256SUMS
```

The checksum only proves the file matches `SHA256SUMS`. Provenance proves which workflow built the file. Each archive, `SHA256SUMS` and both installers have a build provenance attestation, which needs the GitHub CLI:

```sh
gh attestation verify tandem-recorder-x86_64-unknown-linux-gnu.tar.gz --repo fazin-ahamed/tandem
gh attestation verify SHA256SUMS --repo fazin-ahamed/tandem
```

The attestations come from the GitHub-hosted runner's OIDC identity. They are published in the public Sigstore transparency log, so the repository's build records are public. They are not a signature from a person or a company, and they don't make the binaries signed.

## What is unsigned

- Windows: the `.exe` has no Authenticode signature. SmartScreen may block it. Check the checksum and attestation before choosing "Run anyway".
- macOS: the binaries are not signed with a Developer ID and not notarized. Gatekeeper may block the first run. Check the checksum and attestation first.
- Linux: no package signature. Verify with `SHA256SUMS` and the attestation.
- `SHA256SUMS` itself is not signed by a key. Its trust comes from the attestation, or from a checksum you got some other way.

## Targets

| Archive | Built on | Notes |
| --- | --- | --- |
| `tandem-recorder-x86_64-unknown-linux-gnu.tar.gz` | `ubuntu-22.04` | glibc 2.35 or newer |
| `tandem-recorder-aarch64-unknown-linux-gnu.tar.gz` | `ubuntu-22.04-arm` | glibc 2.35 or newer |
| `tandem-recorder-x86_64-apple-darwin.tar.gz` | `macos-15-intel` | |
| `tandem-recorder-aarch64-apple-darwin.tar.gz` | `macos-15` | |
| `tandem-recorder-x86_64-pc-windows-msvc.zip` | `windows-2022` | |

Linux builds use glibc on Ubuntu 22.04. A static musl build, which would also run on older systems, has not been tried yet. The recorder speaks Wayland in Rust and loads no system Wayland library, so nothing known rules it out. The release job fails if a binary needs a glibc symbol newer than 2.35 or a shared library other than the C runtime. Systems older than glibc 2.35 (for example RHEL 8) aren't supported by these archives. Build from source there.

The Linux archives don't need a Wayland or X11 library at install time. The idle check finds them at run time and does nothing without them.

## How to cut a release

1. Merge the change to the release branch. The `build.yml` workflow must pass on that commit. Its `dependencies` job runs `cargo-deny` and can fail on known advisories; see `deny.toml`. Don't tag a commit whose `dependencies` job is red unless you have decided to accept those findings in writing.
2. Create an annotated tag matching `v3.*` on that commit, then push only that tag:

   ```sh
   git tag -a v3.1.0 -m "Tandem recorder v3.1.0" <commit>
   git push origin v3.1.0
   ```

   Don't reuse a tag that has a published release. Pick a new one.
3. Wait for the **Release** workflow in the Actions tab. All five build jobs must pass, then the `release` job.
4. Open the draft under Releases. Check that it has exactly eight assets: five archives, `SHA256SUMS`, `install.sh` and `install.ps1`. The draft is not public, and the installers can't see it.
5. Download `SHA256SUMS` and one archive, run the checksum command above, and run `gh attestation verify` on both.
6. Install from the draft on a machine you can throw away, with `TANDEM_VERSION=v3.1.0 sh install.sh`. Run `tandem --version`. Don't run `tandem setup` on your own machine just to test.
7. Edit the notes if needed and publish. Publishing makes the unpinned installer (`latest`) use this release.

To check the workflow without a release, run **Release** from the Actions tab with "Run workflow". That builds and uploads workflow artifacts only. It creates no release and no attestation.

To test the installer against a release folder on your machine:

```sh
cargo build --release --locked -p tandem-recorder
sh packaging/test-install.sh
```

`test-install.sh` starts a server on `127.0.0.1`, builds an archive from `target/release/tandem`, and runs the installer against it with a temporary HOME. It covers success, a wrong checksum, a missing archive, a missing `SHA256SUMS`, an extra archive entry, a program that won't run, unsupported systems and CPUs, a bad version, non-local `http://`, a truncated script, and the URLs it asks for. It doesn't cover `install.ps1`.

## Not done, and why

- **`.deb` and `.rpm` packages.** Not built. The release uses no packaging tool, so there's nothing small and pinned to add. Use the archive, or build from source.
- **Code signing and notarization.** Needs certificates and an account that the project doesn't have yet. Without them, the first run on macOS and Windows gives a warning.
- **A Homebrew formula, WinGet manifest or other package manager entry.** None exists.
- **Reproducible builds.** The archives are not byte-for-byte reproducible across runs. The attestation records what was built and from which commit.
