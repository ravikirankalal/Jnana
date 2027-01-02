#!/usr/bin/env python3
"""PreToolUse hook: a subagent asks Code Atlas about a name in Jnana's Rust
code before it greps for it, and doesn't read Rust files with sed, cat or head
(the user's word, 2 Jan 2027).

Not here: how Code Atlas is asked (`dev/code-tools/ask.py`), the rule in words
(CLAUDE.md, "Code exploration").

Allowed without asking: constants, texts, `use` lines, files that aren't Rust,
code outside the repository's crates, a pipe's input, and every name this agent has asked Atlas about.
It acts in cloud sessions only, on subagents only, and never blocks when it
can't tell: any error of its own lets the command through.
"""

import json
import os
import re
import shlex
import sys
import time

STATE = os.environ.get("JNANA_ATLAS_STATE", "/tmp/jnana-atlas-first")
ASK = "code-tools/ask.py"
SEARCH = {"grep", "egrep", "fgrep", "rg"}
READERS = {"sed", "cat", "head", "tail", "awk", "less", "bat", "nl"}
# Words in front of a command that aren't the command.
PREFIX = {"do", "then", "else", "{", "!", "time", "command", "sudo", "env", "if", "while", "until"}
DEFINES = re.compile(r"\b(?:fn|struct|enum|trait|impl|mod|type)(?:\s|\\s[+*]?|\\b|\[[^]]*\][+*]?)+([A-Za-z_]\w+)")
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
# Files other than Rust that a search may name.
OTHER = re.compile(r"\.(md|html?|txt|toml|lock|json|ya?ml|sh|py|css|log|sql|csv|diff|patch|out|output|svg|env)$")


def code_names(pattern):
    """The names in a search that Atlas can know: what a `fn`, `struct` … is
    called, `Type::function`, snake_case and CamelCase. Constants and plain
    words aren't."""
    names = set(DEFINES.findall(pattern))
    text = re.sub(r"\\[bBsSwWdD<>]", " ", pattern)
    for word in NAME.findall(text):
        if word.isupper() or len(word) < 4:
            continue
        snake = "_" in word.strip("_") and word == word.lower()
        camel = re.fullmatch(r"(?:[A-Z][a-z0-9]+){2,}", word)
        if snake or camel:
            names.add(word)
    return names


def commands(script):
    """The script's simple commands as (words, reads a pipe)."""
    lines = [l for l in script.replace("\\\n", " ").split("\n") if not l.lstrip().startswith("#")]
    lexer = shlex.shlex("\n".join(lines), posix=True, punctuation_chars=";&|()\n")
    lexer.whitespace = " \t\r"
    lexer.whitespace_split = True
    lexer.commenters = ""
    words, piped = [], False
    for token in lexer:
        if token and set(token) <= set(";&|()\n"):
            if words:
                yield words, piped
            words, piped = [], token == "|"
        else:
            words.append(token)
    if words:
        yield words, piped


def program(words):
    """The command's words from its program on."""
    words = list(words)
    while words:
        first = words[0]
        if first in PREFIX or re.fullmatch(r"[A-Za-z_]\w*=.*", first):
            words.pop(0)
        elif first == "timeout" and len(words) > 2:
            words = words[2:]
        elif first == "git" and len(words) > 1 and words[1] == "grep":
            words.pop(0)
        else:
            break
    return words


def search_of(words):
    """(patterns, paths, includes) of a grep or rg."""
    patterns, paths, includes, rest = [], [], [], words[1:]
    i = 0
    while i < len(rest):
        word = rest[i]
        if word in ("-e", "--regexp"):
            i += 1
            patterns += rest[i : i + 1]
        elif word in ("-g", "--glob", "--include", "-t", "--type"):
            i += 1
            includes += rest[i : i + 1]
        elif word.startswith(("--include=", "--glob=", "--type=")):
            includes.append(word.split("=", 1)[1])
        elif word in ("-A", "-B", "-C", "-m", "-f", "--max-count"):
            i += 1
        elif re.match(r"\d*[<>]", word):
            # A redirection; `2> file` takes the next word with it.
            i += bool(re.fullmatch(r"\d*[<>]+", word))
        elif not word.startswith("-") or word == "-":
            (paths if patterns else patterns).append(word)
        i += 1
    return patterns, paths, includes


def outside(place):
    """Places that Atlas doesn't index."""
    return any(p in place for p in (".cargo/", "docs/", "/vendor", "target/", "/tasks/", ".rustup/"))


def rust_search(paths, includes, cwd_words):
    if outside(cwd_words) or (paths and all(outside(p) or OTHER.search(p) for p in paths)):
        return False
    if includes:
        return any("rs" in i or "rust" in i for i in includes)
    return True


def judge(event, asked):
    """(names newly asked of Atlas, why it is refused or None)."""
    tool, given = event.get("tool_name", ""), event.get("tool_input") or {}
    if "atlas" in tool:
        return set(NAME.findall(json.dumps(given))), None
    if tool == "Grep":
        place = given.get("path") or event.get("cwd") or ""
        kind = [v for v in (given.get("glob"), given.get("type")) if v]
        if not rust_search([place] if place else [], kind, ""):
            return set(), None
        missing = code_names(given.get("pattern", "")) - asked
        return set(), ask_first(missing) if missing else None
    if tool != "Bash":
        return set(), None
    script = given.get("command", "")
    if re.search(r"run\.sh\s+atlas\s+query", script):
        return set(), (
            "Not run: `run.sh atlas query` starts a new Atlas of 1 GB for each question; a dozen side by side filled "
            "the machine's memory. Ask the running one, in your worktree, all questions in one call: "
            "`dev/code-tools/ask.py find A B read 'T::f' callers 'T::f' impact g outline <file>`."
        )
    try:
        parts = [(program(w), piped) for w, piped in commands(script)]
    except ValueError:
        return set(), None
    new = set()
    if ASK in script:
        for words, _ in parts:
            if words and os.path.basename(words[0]) not in SEARCH | READERS:
                new |= set(NAME.findall(" ".join(words)))
    cwd, missing, read = "", set(), []
    for words, piped in parts:
        if not words:
            continue
        name = os.path.basename(words[0])
        if name == "cd" and len(words) > 1:
            cwd = words[1]
        elif name in SEARCH and not piped:
            patterns, paths, includes = search_of(words)
            if rust_search(paths, includes, cwd):
                for pattern in patterns:
                    missing |= code_names(pattern) - asked - new
        elif name in READERS:
            read += [w for w in words[1:] if w.endswith(".rs") and not outside(cwd + "/" + w)]
    if missing:
        return new, ask_first(missing)
    if read:
        return new, (
            f"Not run: {os.path.basename(words_of(read))} is Rust code. One function or type: "
            "`dev/code-tools/ask.py read '<Type::function>'` in your worktree; what is in a file: "
            "`dev/code-tools/ask.py outline <file>`; lines by number: the Read tool with offset and limit. (The user's rule: Code Atlas "
            "first, not sed or cat.)"
        )
    return new, None


def words_of(read):
    return read[0]


def ask_first(missing):
    names = sorted(missing)
    shown = " ".join(names)
    return (
        f"Not run: ask Code Atlas about {', '.join(names)} first; then this grep is free, as the cross-check. "
        f"`dev/code-tools/ask.py find {shown}` in your worktree "
        "gives the definitions; `callers '<Type::function>'` who calls it, `impact` what a change touches, "
        "`read` its code; several in one call, no `&`, `wait` or `timeout` needed. Not found there (a field, a macro, a local name): grep is right. (The user's rule.)"
    )


def main():
    event = json.load(sys.stdin)
    agent = event.get("agent_id")
    if os.environ.get("CLAUDE_CODE_REMOTE") != "true" or not agent:
        return
    os.makedirs(STATE, exist_ok=True)
    safe = re.sub(r"\W", "", agent)
    names = os.path.join(STATE, safe + ".names")
    try:
        with open(names) as f:
            asked = set(f.read().split())
    except FileNotFoundError:
        asked = set()
    new, why = judge(event, asked)
    if new - asked and not why:
        with open(names, "a") as f:
            f.write("\n".join(sorted(new - asked)) + "\n")
    kind = "refused" if why else "atlas" if new else "other"
    with open(os.path.join(STATE, "log"), "a") as f:
        f.write(f"{time.strftime('%H:%M:%S')} {safe} {event.get('tool_name')} {kind}\n")
    if why:
        print(json.dumps({"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": why}}))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # Never in the way for a fault of its own.
        print(f"atlas-first: {error}", file=sys.stderr)
