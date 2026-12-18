# Testing Jnana

Four layers, from fastest to slowest. CI (`.github/workflows/regression.yml`)
runs all four on every push to `main` and every pull request into `main`.

| Layer | What it covers | Where | Needs |
|---|---|---|---|
| Pure unit | Logic without UI or server: SQL splitting, formatting, models, stores | `#[test]` in `crates/*/src` | nothing |
| Headless UI | Views and actions through GPUI's test platform (no window, no GPU) | `crates/*/tests`, `#[gpui::test]` | nothing |
| Live DB | Engines against real servers: connect, stream, cancel, introspect, dropped sessions | `crates/db/tests/live.rs` | Postgres / MariaDB / Oracle, seeded |
| Visual | The real app under Xvfb, scripted, compared pixel by pixel with goldens | `script/regress.sh`, `tests/visual/` | Postgres, Xvfb, built binary |

Agents in this repo never run cargo themselves (see `CLAUDE.md`): request a
build or test run through `.build/queue/<owner>` and read `.build/done/<owner>`.
The commands below are what that service and CI run.

For the terminal there is also a standard query set, `tests/terminal/`
(see its README): the same numbered cases on Postgres, MariaDB and Oracle,
plus agent cases, each with what the terminal should show. QA uses it for
every terminal change and names screenshots by case.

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
There are no pixel goldens: the PNGs are for review against
`docs/prototype/Main.dc.html` and the design canvases.

Known gap: callbacks scheduled with `on_next_frame` or
`request_animation_frame` never run in a headless window. The palette's
shared SQL highlighter is one of them, so the harness calls
`jnana::warm_highlighter(cx)` after `init` to build it at once.

## Visual regression

`script/regress.sh` drives the existing `target/debug/jnana` (it never builds)
with `script/ui-shot.sh` on display `:93` (an Xvfb at 3200×2000 with
`GPUI_X11_SCALE_FACTOR=2`, so the 1440×900 window is captured at 2×) and
compares each screenshot with its golden under `tests/visual/golden/`.

```sh
script/regress.sh                    # every scenario, dark and light
script/regress.sh copy- raw-         # scenarios whose name starts with these
REGRESS_THEMES=dark script/regress.sh
script/regress.sh --update           # re-record all goldens (or name scenarios)
```

A run takes about seven minutes on 4 cores (21 scenarios × 2 themes = 42 runs,
each starting the app fresh; 52 shots).
Failures leave `<theme>-<shot>.actual.png`, `.golden.png` and `.diff.png`
(differing pixels in red) under `tests/visual/results/<scenario>/`, plus the
screen and app log when a step itself failed (e.g. a wait timed out); the
script exits non-zero. `tests/visual/results/` is git-ignored.

Prerequisites: `Xvfb`, `xdotool`, `xwininfo`/`xdpyinfo` (x11-utils),
ImageMagick, `psql`, Mesa's Vulkan driver (`mesa-vulkan-drivers`: the app
renders through wgpu on Vulkan, here llvmpipe), DejaVu fonts
(`fonts-dejavu-core`), and `optipng` for `--update` (optional). Postgres at
`PGHOST`/`PGPORT` as `PGUSER`/`PGPASSWORD` (default `localhost`, `5432`,
`postgres`, `jnana`).

### What a run does

1. Rebuilds database `jnana_regress` from scratch: `dev/seed_postgres.sql`,
   then `tests/visual/fixtures/postgres.sql`, which pins everything the seed
   leaves random or time-dependent (timestamps, prices, UUIDs), turns off
   autovacuum and vacuums, so sizes and row counts shown in the sidebar and
   inspector are the same every run. Nothing outside that database is read.
   (`REGRESS_NO_DB=1` skips this when it is already seeded.)
2. For each `tests/visual/scenarios/*.sh` and each theme: copies a config from
   `tests/visual/config/<name>/` (`default`: two Postgres connections to
   `jnana_regress`, tagged Development so launch never hits the Production
   manual-connect gate; `empty`: none; `sessions`: a confirm-commits profile
   with `max_sessions` 3; `lost`: manual reconnect) into a fresh temp dir, sets the theme in
   its `preferences.json`, and starts the app with `JNANA_NO_KEYCHAIN=1`
   (passwords stay in `connections.json`; the committed one is the local
   test password `jnana`), `TZ=UTC`, `JNANA_LOG=debug` and
   `FONTCONFIG_FILE=tests/visual/fonts.conf`.
3. Runs the scenario's steps and compares each `shot`.

### Writing a scenario

A scenario is a short shell file of steps; coordinates are **logical** pixels
relative to the window's top-left (half the pixel position in a golden).

```sh
# The Copy menu with three rows selected.
start                             # app up, schema loaded, pointer parked
dclick 68 157                     # sidebar: orders (preview + inspector)
wait_log '\] SELECT \* ->'        # the preview statement has run
click 275 405                     # row 1
shift_click 275 465               # ... to row 3
click 926 345                     # Copy ⌄
shot menu $MASK_DURATION
```

| Step | Meaning |
|---|---|
| `config <name>` | config from `tests/visual/config/<name>/` (before `start`; default `default`) |
| `themes dark` | run only these themes (default both) |
| `start` | start the app; with connections, wait for the schema listing |
| `click x y`, `rclick x y`, `dclick x y`, `shift_click x y` | click, then park the pointer and wait for a settled frame |
| `hover x y` | move the pointer there (hover states, submenus) |
| `key ctrl+k`, `type_text panel` | keyboard (xdotool key names) |
| `wait_log <regex>` | wait for a new app log line (each statement's first line is logged as `[conn] <sql> -> <outcome>`) |
| `shot <name> [crop=x,y,w,h] [x,y,w,h ...]` | capture, blank the masks, optionally crop, compare |

No step sleeps for a fixed time: `ui-shot.sh` waits until two consecutive
frames are identical after every action, and `wait_log` waits for the
statement itself. After each click the pointer is parked on an empty stretch
of the title bar, so no hover highlight or tooltip depends on timing; once the
frame has settled it is nudged 2 px and back, because GPUI recomputes hover
only on pointer motion and a click that moves the layout (docking the panel,
closing a menu) could otherwise leave a stale hover on whatever landed under
the click point.

### Phase 4 scenarios

- `sessions`: status bar session segment, session list popover and the join
  picker (confirm-commits profile, `max_sessions` 3; table tabs open sessions).
- `review-binds`: edit a cell, Review (SQL and values, Literal SQL), then Cancel
  and Discard. It never applies, so data is unchanged.
- `zz-activity-bound`: the Activity row for a bound UPDATE. Sorts last and
  restores `orders.total` of row 1 in an EXIT trap.
- `lost`: kills the `jnana_regress` backends (`pg_terminate_backend`), then runs
  a statement to show the lost-session strip and "Outcome unknown". Its profile is fixed to `localhost:5432`, so it supports only that endpoint; with `PGHOST` or `PGPORT` overridden, the kill and the app reach different servers.
- Not covered: "cancel unavailable" only appears on Postgres if the control
  lane fails to open, which cannot be forced deterministically.

### Determinism

- **Masks** (`tests/visual/masks.sh`, magenta in goldens): the backend pid in
  the status bar (every shot; its width also moves "Auto-commit"), session pids,
  the lost-session time and the status bar tail where pid width shifts text, statement
  durations in the output header and the expanded status row, and the
  Activity count (the inspector's query can land before or after the shot). Durations are always 7 monospace
  characters below one second, so nothing beside them moves.
- **Caret**: under Xvfb without a window manager no blinking caret shows up in
  the captures (checked by sampling the editor repeatedly). If one ever
  appears, mask it per scenario.
- **Data**: fixture-pinned; the Postgres version string is pinned by using the
  same minor version (16.15) locally and as CI's service image. The CI image
  initialises its cluster with `en_US.utf8` collation while the local Ubuntu
  cluster uses `C.UTF-8`; no shot depends on the difference today (the first
  CI run matched every golden at 0 px), but a scenario that sorts mixed-case
  or accented text should pin the collation in its query.
- **Fonts**: the app embeds Inter and JetBrains Mono; `fonts.conf` hides every
  system font except DejaVu, so a system Inter of another version cannot take
  over and fallback glyphs come from the same font everywhere.
- **Known stale hover (docked-right)**: after "Dock panel › Right" the grid
  moves under the click point, and in about one run in three GPUI keeps grid
  row 9's hover background even after the pointer is parked and nudged away.
  That row is masked (`MASK_ROW9_RIGHT`) instead of excluded from CI; the rest
  of the shot is still compared. Remove the mask once the app recomputes hover
  after a layout change.
- **Tolerance**: `compare -metric AE -fuzz 3%` (a pixel counts as different
  only if a channel differs by more than 3%) and at most 200 differing pixels
  per shot (`REGRESS_FUZZ`, `REGRESS_PIXELS`). Two runs on the same machine
  differ by 0 pixels; the tolerance is for llvmpipe/Mesa version differences
  between machines (anti-aliasing of glyph edges by a level or two), while a
  1 px layout shift changes tens of thousands of pixels and a changed word
  several hundred.

### Updating goldens

When a UI change is intended: run the suite, look at the `diff.png`s to
confirm only the intended regions changed, then `script/regress.sh --update`
(optionally with scenario names) and review the new goldens in the diff like
any other change. Goldens are lossless, `optipng`-optimised 2× PNGs
(about 14 MB for the 52 shots, so they stay at 2×).

If a masked or cropped region moves because the layout changed, adjust its
rectangle in `masks.sh` or the scenario; the magenta blocks in a golden show
exactly what is ignored.

## CI

`.github/workflows/regression.yml`, job `regression` on `ubuntu-24.04`:

1. Postgres 16.15 service container (`postgres`/`jnana`, database `shop`).
2. apt: GPUI's build dependencies (X11/xcb, xkbcommon, Wayland, Vulkan
   headers, fontconfig/freetype, OpenSSL, D-Bus), Mesa's software Vulkan
   driver, Xvfb, x11-utils, xdotool, ImageMagick, psql, DejaVu.
3. Rust 1.98.1 from `rust-toolchain.toml`; `Swatinem/rust-cache` caches the
   registry and `target/`.
4. Seed `shop`; `cargo test --workspace --all-targets`;
   `JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live -- --exact live_postgres`;
   `cargo build`; `script/regress.sh`.
5. On failure, `tests/visual/results/` (actual, golden and diff images, app
   logs) is uploaded as the `visual-regression-results` artifact.

The first run (commit 69c30b1, run 46594785148) passed every step: all 36
shots matched their goldens at **0 px** under llvmpipe on the hosted runner,
so the fuzz/pixel tolerance is headroom, not something CI relies on. Timings
with a cold cache: tests 7 min, live Postgres 1 min, build 3.5 min, visual
4.5 min (17 min job). `actions/checkout` is on v5 because v4 runs on the
deprecated Node 20.

### Stability record and known-flaky scenarios

No scenario is excluded from the gate. Two consecutive full local runs
(2026-12-01, 4 cores, 34 scenario runs / 36 shots each) were green in 303 s
and 296 s, every shot at 0 px, `docked-right` included (its only allowance is
the row-9 hover mask described under Determinism). A deliberate change
(`row_limit` 500 in `tests/visual/config/default/preferences.json`, so the
status bar reads "Limit 500 rows") fails `main-results` with 2793 px differing
and a diff image marking just that text, so a changed word is well above the
200 px allowance.

Phase 4 update (2026-12-04): goldens re-recorded for the phase 3-4 UI (the
harness profile is now Development; the status bar shows the session and
commit-mode segments) and four scenarios added. Two consecutive full local
runs were green, 52 of 52 shots at 0 px (424 s and 416 s).
