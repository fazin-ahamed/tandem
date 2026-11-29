# SPDX-License-Identifier: AGPL-3.0-only
"""Recognise test, build and lint commands, and whether their exit status shows that the check passed or failed.

The command text stays in the process that calls this. What comes out is a tool name from the fixed list below, a
hash that tells one target from another, and pass, fail or ran.
"""

import hashlib
import re
import shlex

TEST, BUILD, LINT = "test", "build", "lint"

# Programs that are a check on their own.
PROGRAMS = {
    **dict.fromkeys(("pytest", "jest", "vitest", "mocha", "rspec", "phpunit", "ctest", "tox", "nox"), TEST),
    **dict.fromkeys(("tsc",), BUILD),
    **dict.fromkeys(("eslint", "ruff", "flake8", "pylint", "mypy", "pyright", "rubocop", "golangci-lint"), LINT),
}
# Programs where the next word decides.
SUBCOMMANDS = {
    "go": {"test": TEST, "build": BUILD, "vet": LINT},
    "cargo": {"test": TEST, "nextest": TEST, "build": BUILD, "check": BUILD, "clippy": LINT},
    "deno": {"test": TEST, "check": BUILD, "lint": LINT},
    "dotnet": {"test": TEST, "build": BUILD},
    "swift": {"test": TEST, "build": BUILD},
    "zig": {"test": TEST, "build": BUILD},
    "mix": {"test": TEST, "compile": BUILD},
    "mvn": {"test": TEST, "verify": TEST, "compile": BUILD, "package": BUILD},
    "gradle": {"test": TEST, "check": TEST, "build": BUILD},
    "flutter": {"test": TEST, "build": BUILD, "analyze": LINT},
    "make": {"test": TEST, "check": TEST, "build": BUILD, "lint": LINT},
    "just": {"test": TEST, "check": TEST, "build": BUILD, "lint": LINT},
    "rake": {"test": TEST},
    "playwright": {"test": TEST},
    "cypress": {"run": TEST},
    "next": {"build": BUILD, "lint": LINT},
    "vite": {"build": BUILD},
}
PACKAGE_MANAGERS = ("npm", "pnpm", "yarn", "bun")
SCRIPTS = {"test": TEST, "build": BUILD, "lint": LINT, "typecheck": LINT, "type-check": LINT}
PYTHON_MODULES = ("pytest", "unittest", "mypy", "ruff", "flake8", "pylint")
# Words that run another command.
WRAPPERS = (("npx",), ("bunx",), ("pnpm", "exec"), ("npm", "exec"), ("yarn", "exec"), ("poetry", "run"),
            ("uv", "run"), ("pipenv", "run"), ("bundle", "exec"), ("time",), ("nice",), ("env",), ("sudo",))
# Commands whose failure would not be mistaken for the check failing.
QUIET = ("cd", "export", "set", "echo", "source", ".", "pwd", "true")
# Shells report these when the check never ran or was stopped, which says nothing about the code.
NOT_A_RESULT = (126, 127, 130, 137, 143)

LABELS = frozenset([
    *PROGRAMS, *(f"{program} {word}" for program, words in SUBCOMMANDS.items() for word in words),
    *(f"{manager} {script}" for manager in PACKAGE_MANAGERS for script in SCRIPTS),
    "unittest", "django test", "node test", "make", "test task", "build task",
])


def _recognise(words):
    """(label, category, targets) for one simple command, or None."""
    while words and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*=.*", words[0]):
        words = words[1:]
    unwrapped = True
    while words and unwrapped:
        unwrapped = False
        if words[0] == "timeout" and len(words) > 2:
            words, unwrapped = words[2:], True
        for wrapper in WRAPPERS:
            if tuple(words[:len(wrapper)]) == wrapper:
                words, unwrapped = words[len(wrapper):], True
        while words and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*=.*", words[0]):
            words = words[1:]
    if not words:
        return None
    program, rest = words[0].rsplit("/", 1)[-1], words[1:]
    program = {"gradlew": "gradle", "mvnw": "mvn", "py.test": "pytest"}.get(program, program)
    if re.fullmatch(r"python[0-9.]*", program):
        if len(rest) > 1 and rest[0] == "-m" and rest[1] in PYTHON_MODULES:
            program, rest = rest[1], rest[2:]
            if program == "unittest":
                return "unittest", TEST, rest[1:] if rest[:1] == ["discover"] else rest
        elif len(rest) > 1 and rest[0].endswith("manage.py") and rest[1] == "test":
            return "django test", TEST, rest[2:]
        else:
            return None
    if program == "node":
        return ("node test", TEST, [word for word in rest if word != "--test"]) if "--test" in rest else None
    if program in PACKAGE_MANAGERS:
        if rest[:1] == ["run"]:
            rest = rest[1:]
        if not rest:
            return None
        script, variant = rest[0].partition(":")[::2]
        if script in SCRIPTS:
            return f"{program} {script}", SCRIPTS[script], ([variant] if variant else []) + rest[1:]
        return _recognise(rest) if rest[0] in PROGRAMS or rest[0] in SUBCOMMANDS else None
    if program == "ruff" and rest[:1] in (["check"], ["format"]):
        return ("ruff", LINT, rest[1:]) if rest[0] == "check" else None
    if program in PROGRAMS:
        return program, PROGRAMS[program], rest[1:] if program == "vitest" and rest[:1] == ["run"] else rest
    words_for = SUBCOMMANDS.get(program)
    if words_for is None:
        return None
    for index, word in enumerate(rest):
        if word in words_for:
            return f"{program} {word}", words_for[word], rest[index + 1:]
        if not word.startswith(("-", "+")):
            return None
    return ("make", BUILD, []) if program == "make" else None


def _segments(command):
    """[(words, operator after them)] for a command line, or None when it is too complex to read."""
    if len(command) > 8192 or "<<" in command or "`" in command or "$(" in command:
        return None
    lexer = shlex.shlex(command.replace("\\\n", " ").replace("\n", " ; "), posix=True, punctuation_chars=True)
    lexer.whitespace_split = True
    try:
        tokens = list(lexer)
    except ValueError:
        return None
    segments, words, skip = [], [], False
    for token in tokens:
        if skip:
            skip = False
        elif set(token) & set("<>") and set(token) <= set("<>&|"):
            # A redirection: drop it, the file it names and the stream number before it.
            if words and words[-1].isdigit():
                words.pop()
            skip = True
        elif set(token) <= set("();&|"):
            operator = token.strip("()")
            if operator:
                if words:
                    segments.append((words, operator))
                    words = []
        else:
            words.append(token)
    if words:
        segments.append((words, ""))
    return segments


def classify(command):
    """What a command line checks, or None. "pass_shows" and "fail_shows" say which exit results to believe."""
    segments = _segments(command) if isinstance(command, str) else None
    if not segments:
        return None
    found = [(index, check) for index, (words, _) in enumerate(segments) if (check := _recognise(words))]
    if not found:
        return None
    index, (label, category, targets) = found[-1]
    targets = sorted(word for word in targets
                     if not word.startswith("-") and word not in (".", "./...", "...") and not word.isdigit())
    pipefail = any(words[0] == "set" and "pipefail" in words for words, _ in segments)
    operators = [operator for _, operator in segments]
    if pipefail:
        # With pipefail, "check | tail" exits with the check's status, so the rest of that pipe changes nothing.
        end = index
        while end < len(segments) - 1 and operators[end] == "|":
            end += 1
        tail = range(index + 1, end + 1)
        operators[index] = operators[end]
    else:
        tail = range(0)
    pass_shows = ("||" not in operators and "&" not in operators and "|&" not in operators
                  and all(operator in ("&&", "") for position, operator in enumerate(operators)
                          if position >= index and position not in tail))
    fail_shows = pass_shows and all(words[0] in QUIET for position, (words, _) in enumerate(segments)
                                    if position != index and position not in tail)
    identity = hashlib.sha256("\0".join([label, *targets]).encode()).hexdigest()[:16]
    return {"tool": label, "category": category, "id": identity, "broad": not targets,
            "pass_shows": pass_shows, "fail_shows": fail_shows}


def result(found, exit_code):
    if exit_code == 0 and found["pass_shows"]:
        return "pass"
    if (type(exit_code) is int and exit_code != 0 and found["fail_shows"] and exit_code not in NOT_A_RESULT
            and not (exit_code == 5 and found["tool"] == "pytest")):  # pytest found no tests
        return "fail"
    return "ran"


def observed(command, exit_code):
    """The only record of a command that Tandem keeps."""
    found = classify(command)
    if found is None:
        return None
    return {"tool": found["tool"], "category": found["category"], "id": found["id"], "broad": found["broad"],
            "result": result(found, exit_code)}
