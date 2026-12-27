#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Check release references offline. --write refreshes the smoke test and runbook only."""
import argparse
from base64 import b64decode
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
STATIC = Path("apps/dashboard/static")
SMOKE = Path("packaging/smoke-linux.sh")
DOC = Path("docs/platform-smoke-tests.md")
RELEASES = "https://github.com/fazin-ahamed/tandem/releases"
DOWNLOAD = RELEASES + "/download/"
TAG = r"v3\.[0-9]+\.[0-9]+(?:-beta\.[0-9]+)?"


def manifest(root):
    """Verify the exact bytes with the public trust anchor already used by the updater."""
    feed = (root / STATIC / "recorder-update.txt").read_bytes()
    signature, body = feed.split(b"\n", 1)
    updater = (root / "crates/daemon/src/update.rs").read_text()
    key, = re.findall(r'^const KEY: &str = "([^"]+)";$', updater, re.MULTILINE)
    with tempfile.TemporaryDirectory() as tmp:
        # Ed25519 SubjectPublicKeyInfo header followed by the raw public key.
        (Path(tmp) / "public.der").write_bytes(bytes.fromhex("302a300506032b6570032100")
                                               + b64decode(key, validate=True))
        (Path(tmp) / "sig").write_bytes(b64decode(signature, validate=True))
        (Path(tmp) / "body").write_bytes(body)
        result = subprocess.run(
            ["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER",
             "-inkey", "public.der", "-rawin", "-in", "body", "-sigfile", "sig"],
            cwd=tmp, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        if result.returncode:
            raise ValueError("Invalid recorder update signature")
    tag, *lines = body.decode("ascii").splitlines()
    if not re.fullmatch(TAG, tag):
        raise ValueError("Invalid release tag")
    sums = {}
    for line in lines:
        match = re.fullmatch(r"([a-f0-9]{64})  ([a-zA-Z0-9_.-]+)", line)
        if not match or match[2] in sums:
            raise ValueError("Malformed or repeated checksum")
        sums[match[2]] = match[1]
    if not {"install.ps1", "install.sh"} <= sums.keys():
        raise ValueError("Missing installer checksum")
    return tag, sums


def refresh(path, text, tag):
    # Match roles, never history such as the previously timed beta.5 trial.
    if path == SMOKE:
        edits = [(r"^VERSION=\$\{TANDEM_VERSION:-" + TAG + r"\}$", "VERSION=${TANDEM_VERSION:-" + tag + "}")]
    elif path == DOC:
        edits = [
            (r"(?<=-e TANDEM_VERSION=)" + TAG + r"(?= ubuntu:)", tag),
            (r"(?<=\$env:TANDEM_VERSION = ')" + TAG + r"(?=')", tag),
            (r"(?<=irm )https://\S+/install[.]ps1(?= -OutFile)", DOWNLOAD + tag + "/install.ps1"),
            (r"(?<=curl -fsSL )https://\S+/install[.]sh(?= \|)", DOWNLOAD + tag + "/install.sh"),
            (r"(?<=\| TANDEM_VERSION=)" + TAG + r"(?= sh$)", tag),
            (r"(?<=--version` \(expect `)(?:tandem )?v?" + TAG[1:] + r"(?=`\))", "tandem " + tag),
        ]
    else:
        raise ValueError(f"Unmanaged path {path}")
    for pattern, value in edits:
        text, count = re.subn(pattern, value, text, flags=re.MULTILINE)
        if count != 1:
            raise ValueError(f"Missing or duplicate version reference in {path} ({pattern})")
    return text


def check(root, write=False):
    tag, sums = manifest(root)
    errors = []
    pending = {}
    for path in (SMOKE, DOC):
        text = (root / path).read_text()
        candidate = refresh(path, text, tag)
        if text != candidate:
            pending[path] = candidate
    for path, content in pending.items():
        if write:
            (root / path).write_text(content)
        else:
            errors.append(f"{path} needs {tag} (run with --write)")
    # Installer wrappers and the site belong to the publishing workflow.
    wrappers = [
        ("install.sh", "install.sh", f"version={tag}", "$version", f"expected={sums['install.sh']}"),
        ("windows.txt", "install.ps1", f"$env:TANDEM_VERSION = '{tag}'", "$env:TANDEM_VERSION",
         f".Hash -ne '{sums['install.ps1']}'"),
    ]
    for path, name, version, variable, digest in wrappers:
        source = (root / STATIC / path).read_text()
        if (version not in map(str.strip, source.splitlines()) or digest not in source
                or f'"{DOWNLOAD}{variable}/{name}"' not in source):
            errors.append(f"{STATIC / path} must use {tag} and the signed {name} checksum")
    site = (root / "site/index.html").read_text()
    assets = [name for name in sums if name.endswith((".dmg", "-setup.exe", "-linux-gnu.tar.gz"))]
    links = re.findall(r'href="(' + re.escape(DOWNLOAD) + r'[^"]+)"', site)
    if len(assets) < 5 or sorted(links) != sorted(DOWNLOAD + tag + "/" + name for name in assets):
        errors.append(f"site/index.html downloads disagree with {tag}")
    if RELEASES + "/tag/" + tag not in (root / "README.md").read_text():
        print(f"Advisory: README.md has no release link for {tag}. File unchanged.", file=sys.stderr)
    if errors:
        raise ValueError("\n".join(errors))
    return tag


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="Read-only validation (default)")
    mode.add_argument("--write", action="store_true", help="Refresh generated smoke references")
    try:
        print("Checked", check(ROOT, parser.parse_args().write))
    except (OSError, ValueError) as error:
        sys.exit(str(error))
