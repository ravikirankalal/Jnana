#!/usr/bin/env python3
"""PreToolUse hook: a subagent doesn't explore Jnana's Rust code with shell
commands. Code Atlas knows the code, Claude's own Grep tool finds text, the Read
tool reads lines (the user's word, 2 Jan 2027).

Not here: how Code Atlas is asked (`dev/code-tools/ask.py`), the rule in words
(CLAUDE.md, "Code exploration").

Refused in Bash: grep, rg or git grep over Rust code; sed, cat, head and the
like on a `.rs` file; starting a new Code Atlas per question. Never blocked: a
command with `git diff` in it, a pipe's input, files that aren't Rust, code
outside the repository's crates. It acts in cloud sessions only, on subagents only,
and lets a command through when it can't tell.
"""

import json
import os
import re
import shlex
import sys
import time

LOG = os.environ.get("JNANA_ATLAS_LOG", "/tmp/jnana-atlas-first.log")
SEARCH = {"grep", "egrep", "fgrep", "rg"}
READERS = {"sed", "cat", "head", "tail", "awk", "less", "bat", "nl"}
# Words in front of a command that aren't the command.
PREFIX = {"do", "then", "else", "{", "!", "time", "command", "sudo", "env", "if", "while", "until"}
# Files other than Rust that a search may name.
OTHER = re.compile(r"\.(md|html?|txt|toml|lock|json|ya?ml|sh|py|css|log|sql|csv|diff|patch|out|output|svg|env)$")
INSTEAD = (
    "Not run: Jnana's Rust code isn't explored with {what} in the shell (the user's rule). "
    "Names, in your worktree, all in one call: `dev/code-tools/ask.py find A read 'T::f' callers 'T::f' impact g "
    "outline <file>`. Text, constants, leftovers, a cross-check: the Grep tool. Lines by number: the Read tool."
)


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
        if words[0] in PREFIX or re.fullmatch(r"[A-Za-z_]\w*=.*", words[0]):
            words.pop(0)
        elif words[0] == "timeout" and len(words) > 2:
            words = words[2:]
        elif words[0] == "git" and len(words) > 1 and words[1] == "grep":
            words.pop(0)
        else:
            break
    return words


def elsewhere(place):
    return any(p in place for p in (".cargo/", "docs/", "/vendor", "target/", "/tasks/", ".rustup/"))


def searches_rust(words, cwd):
    """Whether a grep or rg looks through Rust code."""
    if elsewhere(cwd):
        return False
    includes = [w for w in words if re.match(r"--(include|glob|type)=", w)]
    if includes:
        return any("rs" in i or "rust" in i for i in includes)
    named = [w for w in words[1:] if not w.startswith("-")][1:]
    return not (named and all(elsewhere(n) or OTHER.search(n) or re.match(r"\d*[<>]", n) for n in named))


def refusal(script):
    if re.search(r"\bgit\b[^;&|\n]*\bdiff\b", script):
        return None
    if re.search(r"run\.sh\s+atlas\s+query", script):
        return INSTEAD.format(what="a new Code Atlas per question (1 GB each)")
    cwd = ""
    for words, piped in commands(script):
        words = program(words)
        if not words:
            continue
        name = os.path.basename(words[0])
        if name == "cd" and len(words) > 1:
            cwd = words[1]
        elif name in SEARCH and not piped and searches_rust(words, cwd):
            return INSTEAD.format(what=name)
        elif name in READERS and any(w.endswith(".rs") and not elsewhere(cwd + "/" + w) for w in words[1:]):
            return INSTEAD.format(what=name)
    return None


def main():
    event = json.load(sys.stdin)
    if os.environ.get("CLAUDE_CODE_REMOTE") != "true" or not event.get("agent_id"):
        return
    script = (event.get("tool_input") or {}).get("command", "")
    try:
        why = refusal(script)
    except ValueError:  # Quotes the shell reads and this doesn't.
        why = None
    with open(LOG, "a") as f:
        kind = "refused" if why else "atlas" if "code-tools/ask.py" in script else "other"
        f.write(f"{time.strftime('%H:%M:%S')} {event['agent_id']} {kind}\n")
    if why:
        print(json.dumps({"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": why}}))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # Never in the way for a fault of its own.
        print(f"atlas-first: {error}", file=sys.stderr)
