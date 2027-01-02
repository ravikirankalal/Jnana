# Code Atlas (developer agents, cloud sessions)

A third-party tool that indexes the source and answers questions about it, in a container.
Developer agents alone maintain this folder. The app never depends on it.

- Project: [shadow-library/code-atlas](https://github.com/shadow-library/code-atlas) (Rust, binary
  `catl`; no LICENSE file, `Cargo.toml` says MIT). Pinned to commit `4811c4e`.
- MCP entry `code-atlas` (14 reading tools).

**An answer is a lead. Check it in the source before acting on it. "No callers" does not mean
there are none.** Calls through a value (`x.method()`, chains, `file.read(cx).f()`) are often
guessed by name or left unresolved.

**Brand-new session:** the image is not there when the MCP servers start, so `code-atlas` fails to
connect. Use `run.sh` from a shell once the image is built (or reconnect the server then).

Code Analyzer (tree-sitter-analyzer) was tried and dropped on 25 Dec 2026 at the user's word; do not add it again.
Its answers were large and reported 0 callers where there were some, its index went stale on any edit, and its writing actions could not be switched off.

## What it is good for (measured 25 Dec 2026, about 800 Rust files)

Use `grep` first for "where is this name": it was complete and as small or smaller.

| Question | Command | Measured |
|---|---|---|
| What would a change touch, through several layers | `impact` | all 13 call sites of one method, plus transitive callers and tests; 8.6 kB. Two sites appear only under "unresolved risk" |
| Who implements a trait method | `impact`, `hierarchy <Trait>` | right; 1.3 kB |
| Who calls it | `callers` | right; 0.3 to 0.9 kB |
| Outline of a file | `outline` | complete; 2 kB, against 12.9 kB to read the file |

Costs: a 166 MB image that builds in about 5 minutes; first index 11 s (0.9 GB peak, sampled),
3 s after one change, by itself, on the next query; 170 MB of index per tree; a query takes 3 to 4 s
from a shell and 0.3 s over MCP; the MCP tool definitions are 11 kB. Code Atlas's own agent
evaluation found no gain in correctness and 19 to 25% more tokens.

## From a shell

```sh
dev/code-tools/ask.py find door_stands read 'UserSession::exec' callers 'UserSession::exec'
```

`ask.py` keeps Atlas running for the worktree it is called in, so an answer takes some 0.02 to 0.1 s; `run.sh … query`
starts it anew for every question, 4 to 5 s (measured 2 Jan 2027). The start takes about 9 s, reading in an edit about 5 s,
each running Atlas 0.5 to 1.3 GB of memory; it ends after an hour unused. Use `run.sh` for what `ask.py` doesn't offer.

For a brand-new session, for agents that started before the MCP entry existed, and for any
worktree other than the session's own (an MCP server answers only about the tree it started in).

```sh
run=dev/code-tools/run.sh
$run atlas build                       # once per session; the hook does this
$run atlas index -C /path/to/worktree  # optional: any query indexes what changed

$run atlas query -C /path/to/worktree callers 'Workspace::show_agent_file'
$run atlas query impact  'QueryTab::is_waiting_for_connection'
$run atlas query outline crates/query/src/tab/lease.rs
$run atlas query hierarchy Dialect
# "ambiguous target": pass the full key that the answer prints.
```

## The container

`run.sh` does nothing outside a cloud session (`CLAUDE_CODE_REMOTE=true`) or without Docker. Each
run has no network, a read-only root, no capabilities, `no-new-privileges`, a non-root user, 2 CPUs,
2 GB of memory and 256 processes, and mounts only a Jnana checkout, read-only. Indexes are Docker
volumes (`docker volume ls | grep jnana-code-`), one per tree and pin; remove old ones by name.

- Left out: `target/`, `docs/archive/`, and vendored code (`crates/db/vendor`).
  `CODE_TOOLS_VENDOR=1` puts vendored code in (a separate index).
- `atlas_edit` (its one writing tool) is off by its tool profile and the mount is read-only. Its
  language servers, their downloads and SCIP are off by environment. LLM use is off by default and
  there is no network. The shell `query` allows reading commands only.
- In a new cloud session the hook (`.claude/hooks/session-start.sh`) builds the image and indexes
  in the background (log: `/tmp/jnana-code-tools.log`; about 6 minutes, about 4 GB of build cache).
  It never delays or fails the session start.

## Updating the pin

1. Fetch the new commit into an empty folder outside the repository. Read, before building:
   build scripts (`build.rs`), new dependencies and their sources, anything that opens the network,
   sends telemetry, runs commands or writes files, and the list of MCP tools (a new tool that writes
   or runs something must stay off). Never run their scripts on the host.
2. Change `ATLAS_COMMIT` in `atlas.Dockerfile`. Check `vendor/tree-sitter` against the crates.io
   release (only `src/stack.c` differed). Compare its `READ_ONLY_TOOLS` with the list in `run.sh`,
   and the `project` and `mcp` command flags that `run.sh` uses.
3. Base images are pinned by digest in the Dockerfile.
4. `run.sh atlas build`, `index`, then ask the questions above and compare with `grep`.
