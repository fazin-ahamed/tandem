#!/usr/bin/env python3
"""Replay just the reviewed native scorers and study adapters, entirely in scratch."""
import argparse
import hashlib
import io
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
STUDY = "d59e55330777e4fdb82727ce8acb18e026ce45b41ffc5c09bf26b18413bd38c2"
TANDEM = "6747d1148b3fb69e7e853131a98f97a498154832"
KAIROS = "23885fcaf2eb11beaecab5599232aa737d82f6ad"
HINDSIGHT = "634911054649bd8c502b67eff47f084247164dad"
OLD = "657f91d7f00d87339d5e306f41b7752bb449759d"
PINS = {
    KAIROS: "748e3e9074217a05265782e10d66b5ec9048954151cfc3a2519c4d627a94ad23",
    HINDSIGHT: "3e27f9a4d5fcab4bdd203e9580a7dfe0d5690bd900b985f3745a0ed2a8e38caf",
    OLD: "de6d6214bb2f38c479af83cf23381bd810a5162d12a0baf9c0c626bb0c1b381a",
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def extract_peers(work, cache):
    for sha, expected in PINS.items():
        name = "kairos" if sha == KAIROS else "Hindsight"
        if cache:
            body = (cache / f"{sha}.tar.gz").read_bytes()
        else:
            url = f"https://codeload.github.com/hackclub/{name}/tar.gz/{sha}"
            with urllib.request.urlopen(url, timeout=60) as response:
                body = response.read()
        if digest(body) != expected:
            raise ValueError(f"{name} archive differs for {sha}")
        with tarfile.open(fileobj=io.BytesIO(body)) as tar:
            if tar.pax_headers.get("comment") != sha:
                raise ValueError(f"Wrong revision for {name}")
            for m in tar:
                rel = m.name.removeprefix(f"{name}-{sha}/")
                if m.isfile() and (rel == "Cargo.toml" or rel.startswith((
                    "crates/core/", "crates/hindsight-core/",
                    "packaging/gnome-extension/", "packaging/godot-addon/",
                ))):
                    m.name = rel
                    tar.extract(m, work / sha, filter="data")

    def core(pin):
        base = work / pin / "crates/hindsight-core"
        return {p.relative_to(base): digest(p.read_bytes()) for p in base.rglob("*") if p.is_file()}

    current = core(HINDSIGHT)
    if not current or current != core(OLD):
        raise ValueError("Hindsight core differs from study pin")
    print("Hindsight core files unchanged:", len(current))
    for pin, crate in ((KAIROS, "core"), (HINDSIGHT, "hindsight-core")):
        path = work / pin / "crates" / crate / "Cargo.toml"
        text = path.read_text().replace("[package]", '[package]\nworkspace = "../.."')
        if pin == KAIROS:
            text = re.sub(r'"=(?=[0-9])', '"', text)
        path.write_text(text)


def replay(work, study):
    tandem = work / "tandem"
    snapshot = subprocess.check_output([
        "git", "archive", TANDEM, "Cargo.toml", "crates/engine", "crates/events",
        "crates/daemon/src/composing.rs", "policies", "research/peer-benchmark/Cargo.toml",
    ], cwd=ROOT)
    with tarfile.open(fileobj=io.BytesIO(snapshot)) as tar:
        tar.extractall(tandem, filter="data")
    app = work / "replay"
    src = app / "src"
    (src / "bin").mkdir(parents=True)
    manifest = (tandem / "research/peer-benchmark/Cargo.toml").read_text()
    (app / "Cargo.toml").write_text(manifest.replace("../../crates/", f"{tandem}/crates/")
        .replace("peers/kairos", str(work / KAIROS)).replace("peers/hindsight", str(work / HINDSIGHT)))
    prefix = "Tandem_100_Pass_Research/"
    harness = prefix + "calculation/harness/"
    lock = study.read(harness + "Cargo.lock").replace(
        b'name = "hindsight-core"\nversion = "0.2.0"', b'name = "hindsight-core"\nversion = "0.2.1"')
    (app / "Cargo.lock").write_bytes(lock)
    print("Composite lock SHA-256:", digest(lock))
    for name in study.namelist():
        if name == prefix + "judge/judge_fixture.rs":
            path = src / "bin/judge_fixture.rs"
        elif re.fullmatch(r"src/[a-z_]+\.rs", name.removeprefix(harness)):
            path = src / Path(name).name
        else:
            continue
        text = study.read(name).decode()
        path.write_text(re.sub(r'"(?:\.\./){3,4}(?=crates/|policies/)', f'"{tandem}/', text))
    shutil.copyfile(HERE / "common.rs", src / "bin/common.rs")
    target = work / "target"
    settings = dict(os.environ, CARGO_TARGET_DIR=str(target), TMPDIR=str(work),
                    CARGO_BUILD_JOBS="3", CARGO_INCREMENTAL="0", CARGO_PROFILE_RELEASE_LTO="false",
                    CARGO_PROFILE_RELEASE_CODEGEN_UNITS="8")

    def check(label, command, expected, **env):
        exe, *args = command.split()
        out = subprocess.check_output([target / "release" / exe, *args], cwd=work, env=env)
        print(label, len(out.splitlines()), digest(out), flush=True)
        if out != expected:
            raise ValueError(f"{label} changed, expected {digest(expected)}")

    for corrected in (False, True):
        if corrected:
            # Only this hash-pinned, reviewed transformation runs from the study ZIP.
            subprocess.run([sys.executable, "-I", "-", src / "hindsight.rs"], check=True,
                           input=study.read(prefix + "judge/fixed_editor.py"), cwd=work)
        subprocess.run(["cargo", "build", "--release", "--locked", "--bins"],
                       check=True, cwd=app, env=settings)
        if not corrected:
            check("common", "common", (HERE / "common.jsonl").read_bytes())
        paths = (["judge/native_fixed", "judge/casebook_fixed", "judge/recovery_fixed"]
                 if corrected else ["judge/native", "calculation/casebook", "calculation/recovery_peers"])
        runs = [(paths[0], "judge_fixture", ""), (paths[1], "peer-benchmark casebook", ""),
                (paths[2], "peer-benchmark recovery_sweep", "peers")]
        if corrected:
            runs.append(("calculation/recovery_base", "peer-benchmark recovery_sweep", "base"))
        for label, command, variant in runs:
            extra = dict(RECOVERY_VARIANT=variant, RECOVERY_SALT="281220260710") if variant else {}
            check(label, command, study.read(prefix + label + ".jsonl"), **extra)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("study", type=Path)
    parser.add_argument("--archives", type=Path, help="Directory with pinned <commit>.tar.gz files")
    args = parser.parse_args()
    body = args.study.read_bytes()
    if digest(body) != STUDY:
        parser.error("Expected the reviewed Tandem_100_Pass_Research.zip")
    with tempfile.TemporaryDirectory(dir="/var/tmp", prefix="tandem-compare-") as scratch:
        extract_peers(Path(scratch), args.archives)
        with zipfile.ZipFile(io.BytesIO(body)) as archive:
            replay(Path(scratch), archive)
