# Jnana — agent notes

Lightweight GPU-accelerated SQL client (PostgreSQL, MySQL, Oracle) in Rust on **GPUI Kit**.

- UI stack: `gpui-kit =0.11.0` only (re-exports GPUI = `gpui-pre 0.3.14`). Never add `gpui` directly.
- Before UI work read `.claude/skills/gpui-kit-design-guides` and `.claude/skills/gpui-kit` (normative).
- Local docs: `docs/reference/gpui-kit/` (component pages, guides), `docs/reference/gpui/` (README, examples, `API-INDEX.md`).
  When unsure of a signature, grep the crate source in `~/.cargo/registry/src/*/gpui-component-0.11.0/` / `gpui-base-0.11.0/`.
- Design plan: `docs/DESIGN.md`. Tokens only from `cx.theme()`; no raw colors or `px()` in app UI except documented hairlines.
- Layout: capability crates under `crates/` (`db` = engines, no UI; `app` = shell).
- Shortcuts (secondary = ⌘ on macOS, Ctrl elsewhere): ⌘K palette, ⌘; and ⌘, preferences, ⌘↵ run statement, ⌘⇧↵ run script, Esc cancel, ⌘T new tab, ⌘W close tab, ⌘N new connection, ⌘B sidebar, ⌘J activity. ⌘/ intentionally unbound for now.
- Local test DBs: Postgres `postgres/jnana@localhost:5432/shop`, MariaDB `jnana/jnana@localhost:3306/shop`, Oracle Free (docker `oracle`) `jnana/jnana@localhost:1521/FREEPDB1`. Seeds in `dev/`.
- Ownership: see `docs/OWNERSHIP.md`. Each agent edits only the paths it owns and implements the contracts there; the orchestrator owns root Cargo.toml, docs, git.
- Mockups before product (the user's standing preference): any new or changed UI is first drawn as a Claude Design canvas (Artifact, Design type, Jnana's tokens, kit standard tabs) and shown to the user; build it in the app only after they approve. Current canvas: Jnana v2 phase 1.
- Visual target (approved by the user): `docs/prototype/Main.dc.html` (layout, copy, exact light/dark token values in `renderVals()`).
- Deleting files (the user's standing instruction): always dry-run first. Print exactly what would be removed (`find … -print`, `ls`, or `rm -i`-free listing with sizes), check the list, then delete with the same selector using absolute paths. Never `rm` a relative path that could resolve outside `target/` or the scratchpad.
- Build for speed: the warm `target/` (~11 GB) is shared; never `cargo clean`, never change `rustflags` or dependency profile settings casually (either invalidates every cached crate: ~20 min rebuild on 4 cores). Code owners never run cargo: request a build with `touch .build/queue/<owner>` and read `.build/done/<owner>` + `.build/out/<crate>.txt`; `touch .build/queue/full` for a binary. `script/build-service.sh` is the only builder (one fixed whole-workspace command keeps feature resolution and the cache stable). Linking already uses Rust's bundled LLD (default on x86_64 Linux since 1.90), so no extra linker setup is needed. Framework crates are opt-level 3 in dev (root Cargo.toml) so debug builds run fast.
- Driving the app for screenshots: use `script/ui-shot.sh` (start / click / key / type / shot / stop). It waits on conditions (window mapped, screen settled), never fixed sleeps. `start <display> <cfg> 2` renders at 2x like a Retina screen; compare against mockups at 2x.
- Verification runs: any owner may launch the existing `target/debug/jnana` (never build it) on its own Xvfb display: shell :99, explorer :98, query :97.
- Builds never wait for the user's go-ahead, but run them efficiently (the user's standing instruction): one build per finished batch of work, `check` unless a binary is needed, no duplicate or side builds (separate worktrees, ad-hoc `cargo` runs), and reuse the last binary for visual checks.
- Testing is batched (the user's standing instruction): while building, run only `cargo check` builds (one per finished chunk of work). Write unit and headless tests with the code, but don't run them per ticket or per step; all tests (workspace suite, live DBs, visual regression, app QA) run together in the QA phase. The build service still accepts `test-<crate>`, `tests` and `live` for that phase.
- Build requests are batched: request a build only when a ticket is complete or a substantial chunk of work (a whole feature or a set of related edits) is ready — never per small edit. Keep working while it builds; fix diagnostics when `.build/done/<owner>` updates. The service enforces a 45 s quiet period and a 3-minute minimum gap between plain checks (full builds and test runs are not delayed).
