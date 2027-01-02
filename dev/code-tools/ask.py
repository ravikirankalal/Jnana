#!/usr/bin/env python3
"""Ask Code Atlas about the worktree one stands in, at once.

    dev/code-tools/ask.py find door_stands read 'UserSession::held' callers 'UserSession::exec'

Each word after a verb is a question of its own: find, read, outline, callers,
callees, impact, hierarchy, search. `-C <worktree>` asks about another one.

The first question starts Atlas for that worktree (about 9 s) and leaves it
running; from then on an answer takes some 0.02 s, where a fresh start for
each question took 5 s. It sees edits by itself and ends after an hour unused.

Not here: the container and its limits (`run.sh`, which this starts).
"""

import fcntl
import hashlib
import json
import os
import socket
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.realpath(__file__))
STATE = os.environ.get("JNANA_ATLAS_SERVERS", "/tmp/jnana-atlas-servers")
UNUSED = 3600
VERBS = {
    "find": lambda x: ("atlas_symbol", {"target": x, "mode": "find"}),
    "read": lambda x: ("atlas_symbol", {"target": x, "mode": "source"}),
    "outline": lambda x: ("atlas_symbol", {"target": x, "mode": "outline"}),
    "hierarchy": lambda x: ("atlas_symbol", {"target": x, "mode": "hierarchy"}),
    "callers": lambda x: ("atlas_callers", {"target": x}),
    "callees": lambda x: ("atlas_callees", {"target": x}),
    "impact": lambda x: ("atlas_impact", {"targets": [x]}),
    "search": lambda x: ("atlas_search", {"query": x}),
}


def place(tree):
    os.makedirs(STATE, mode=0o700, exist_ok=True)
    return os.path.join(STATE, hashlib.sha256(tree.encode()).hexdigest()[:12])


class Atlas:
    """The running Atlas of one worktree, spoken to in MCP over its stdio."""

    def __init__(self, tree):
        self.process = subprocess.Popen(
            [os.path.join(HERE, "run.sh"), "atlas", "serve", "-C", tree],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.lock, self.count = threading.Lock(), 0
        self.call("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                                 "clientInfo": {"name": "ask", "version": "1"}})
        self.write({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def write(self, message):
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def call(self, method, params):
        with self.lock:
            self.count += 1
            self.write({"jsonrpc": "2.0", "id": self.count, "method": method, "params": params})
            for line in self.process.stdout:
                answer = json.loads(line)
                if answer.get("id") == self.count:
                    return answer
        raise EOFError("Code Atlas ended")

    def ask(self, verb, what):
        tool, arguments = VERBS[verb](what)
        answer = self.call("tools/call", {"name": tool, "arguments": arguments})
        parts = answer.get("result", {}).get("content", [])
        return "\n".join(p.get("text", "") for p in parts) or json.dumps(answer.get("error", answer))


def serve(tree):
    """Answers on the worktree's socket until unused for an hour."""
    base = place(tree)
    lock = open(base + ".lock", "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        return  # Another one is starting or running.
    if os.path.exists(base + ".sock"):
        os.unlink(base + ".sock")
    atlas = Atlas(tree)
    door = socket.socket(socket.AF_UNIX)
    door.bind(base + ".sock")
    door.listen(16)
    door.settimeout(UNUSED)

    def answer(caller):
        with caller, caller.makefile("rw") as pipe:
            try:
                said = [atlas.ask(verb, what) for verb, what in json.loads(pipe.readline())]
                pipe.write(json.dumps(said))
            except (EOFError, BrokenPipeError, ValueError):
                os.unlink(base + ".sock")
                os._exit(1)  # The next question starts it anew.

    try:
        while True:
            caller, _ = door.accept()
            threading.Thread(target=answer, args=(caller,), daemon=True).start()
    except TimeoutError:
        pass
    finally:
        os.unlink(base + ".sock")
        atlas.process.terminate()


def reach(tree):
    base, started = place(tree), None
    until = time.time() + 60
    while time.time() < until:
        line = socket.socket(socket.AF_UNIX)
        try:
            line.connect(base + ".sock")
            return line
        except (FileNotFoundError, ConnectionRefusedError):
            line.close()
        if started is None or (started.poll() not in (None, 0)):
            if started is not None:
                break
            started = subprocess.Popen([sys.executable, os.path.realpath(__file__), "--serve", tree],
                                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                       stderr=open(base + ".log", "w"), start_new_session=True)
        time.sleep(0.1)
    sys.exit("ask: Code Atlas didn't start; see `dev/code-tools/run.sh atlas query find x` and " + base + ".log")


def main(words):
    tree = os.getcwd()
    if words[:1] == ["--serve"]:
        return serve(words[1])
    if words[:1] == ["-C"]:
        tree, words = words[1], words[2:]
    found = subprocess.run(["git", "-C", tree, "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    if found.returncode:
        sys.exit("ask: not in a worktree: " + tree)
    questions, verb = [], None
    for word in words:
        if word in VERBS:
            verb = word
        elif verb is None:
            sys.exit(__doc__)
        else:
            questions.append((verb, word))
    if not questions:
        sys.exit(__doc__)
    with reach(os.path.realpath(found.stdout.strip())) as line, line.makefile("rw") as pipe:
        pipe.write(json.dumps(questions) + "\n")
        pipe.flush()
        answers = json.loads(pipe.readline() or "null")
    if answers is None:
        sys.exit("ask: Code Atlas ended; ask again")
    for (verb, what), said in zip(questions, answers):
        print(f"== {verb} {what}\n{said}\n")


if __name__ == "__main__":
    main(sys.argv[1:])
