# Testing Jnana

Three layers, from fastest to slowest. CI (`.github/workflows/regression.yml`,
named "Tests") runs the first three on every push to `main` and every pull
request into `main`; the live job runs Postgres only.

| Layer | What it covers | Where | Needs |
|---|---|---|---|
| Pure unit | Logic without UI or server: SQL splitting, formatting, models, stores | `#[test]` in `crates/*/src` | nothing |
| Headless UI | Views and actions through GPUI's test platform (no window, no GPU) | `crates/*/tests`, `#[gpui::test]` | nothing |
| Live DB | Engines against real servers: connect, stream, cancel, introspect, dropped sessions | `crates/db/tests/live.rs` | Postgres / MariaDB / Oracle, seeded |

The visual regression suite (`script/regress.sh`, `tests/visual/` and its
goldens) was removed in phase 24, with the JS mock stack. There is no
automatic pixel comparison: look at a render when geometry is the question.

Agents in this repo never run cargo themselves (see `CLAUDE.md`): request a
build or test run through `.build/queue/<owner>` and read `.build/done/<owner>`.
The commands below are what that service and CI run.

For the terminal there is also a standard query set, `tests/terminal/`
(see its README): the same numbered cases on Postgres, MariaDB and Oracle,
plus agent cases, each with what the terminal should show. QA uses it for
every terminal change.

## Pure unit and headless UI

```sh
cargo test --workspace --all-targets
```

## Live database tests

Skipped unless `JNANA_LIVE_TESTS=1`. They use the local servers from
`CLAUDE.md` (database `shop`, seeds in `dev/`):

```sh
psql -h localhost -U postgres -d shop -f dev/seed_postgres.sql
JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live                       # all engines
JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live -- --exact live_postgres   # Postgres only (CI)
```

CI has only a Postgres service, so it runs `live_postgres` alone; the MySQL,
Oracle, dropped-session and timing tests need all three servers.

## Headless screenshots

`crates/shots` draws the real `Workspace` in a GPUI test window with the real
offscreen Metal renderer, the real text system and the embedded fonts, at
1440×900 and 2× scale, light and dark. It needs no server, Xvfb or built
binary. It runs on macOS only: elsewhere, or with no GPU renderer, it prints
why it skipped and passes, so Linux CI is unaffected. Connections are simulated
(`ConnectionRegistry::simulate_session`), runs are replayed
(`QueryTab::replay_run`) and History is seeded on disk.

```sh
touch .build/queue/test-shots        # agents: results in .build/test-shots.log
cargo test -p jnana-shots            # all screens
cargo test -p jnana-shots -- palette terminal   # screens by name prefix
```

It writes `target/shots/<screen>-<theme>.png` (set `JNANA_SHOTS_DIR` to change
the folder). The screens are start, workspace, grid and editor menus, ⌘K
palette, sidebar and inspector, Activity, every Preferences section, the
connection dialog per engine and Safety, and terminal (Result history and
Compare were removed in phase 23).

Each capture is checked only to have rendered at 2880×1800 and not be blank.
There are no pixel goldens: the PNGs are for review against the boards in
`crates/mocks` and `docs/DESIGN.md`.

Known gap: callbacks scheduled with `on_next_frame` or
`request_animation_frame` never run in a headless window. The palette's
shared SQL highlighter is one of them, so the harness calls
`jnana::warm_highlighter(cx)` after `init` to build it at once.
