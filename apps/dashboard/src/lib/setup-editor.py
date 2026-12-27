# SPDX-License-Identifier: AGPL-3.0-only
import configparser, getpass, os, re, stat, tempfile, warnings
from pathlib import Path

def check(ok):
    if not ok:
        raise SystemExit("Check your WakaTime configuration manually. No settings changed.")

def read(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_mode & 0o200)
    if hasattr(os, "getuid"):
        check(info.st_uid == os.getuid())
    return path.read_bytes()

path = Path.home() / ".wakatime.cfg"
check(not os.environ.get("WAKATIME_HOME"))
before = read(path)
text = (before or b"").decode("utf-8-sig")
ini = configparser.RawConfigParser()
try:
    ini.read_string(text)
except configparser.Error:
    check(False)
check(all(s == "settings" or s.strip().lower() != "settings" for s in ini.sections()))
warnings.simplefilter("error", getpass.GetPassWarning)
key = getpass.getpass("Paste your Tandem editor key: ").strip()
check(re.fullmatch(r"[a-zA-Z0-9_.~-]+", key))
values = {"api_url": __TANDEM_URL__, "api_key": key}
nl = "\r\n" if "\r\n" in text else "\n"
lines = text.splitlines(True)
block = False
at = None
for i, line in enumerate(lines):
    section = re.match(r"^\s*\[([^]]+)\]", line)
    if section:
        block = section[1] == "settings"
        if block:
            at = i+1
    elif block:
        match = re.fullmatch(r"([ \t]*(api_key|api_url)\s*[=:][ \t]*)(.*?)([ \t]+[;#].*|[ \t]*)(\r?\n)?", line, re.I)
        if match:
            field = match[2].lower()
            check(field in values and "\n" not in ini.get("settings", field))
            lines[i] = match[1] + values.pop(field) + match[4] + (match[5] or "")
if at is None:
    if lines and not lines[-1].endswith("\n"):
        lines[-1] += nl
    lines.append("[settings]" + nl)
    at = len(lines)
if values and not lines[at-1].endswith("\n"):
    lines[at-1] += nl
lines[at:at] = [k+" = "+v+nl for k,v in values.items()]
after = "".join(lines).encode("utf-8-sig" if (before or b"").startswith(b"\xef\xbb\xbf") else "utf-8")
if after != before:
    fd, name = tempfile.mkstemp(dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as tmp:
            tmp.write(after)
            tmp.flush()
            os.fsync(tmp.fileno())
        check(read(path) == before)
        if before is not None:
            backup = path.with_name(".wakatime.cfg.bak")
            for n in range(100):
                dest = backup if n == 0 else backup.with_suffix(".bak."+str(n))
                try:
                    with open(os.open(dest, os.O_WRONLY|os.O_CREAT|os.O_EXCL, 0o600), "wb") as out:
                        out.write(before)
                        out.flush()
                        os.fsync(out.fileno())
                except FileExistsError:
                    continue
                print("Restore by copying this backup over .wakatime.cfg:", dest)
                break
            else:
                check(False)
        check(read(path) == before)
        os.replace(name, path)
    finally:
        if os.path.exists(name):
            os.unlink(name)
print("Settings ready. Restart your editor.")
