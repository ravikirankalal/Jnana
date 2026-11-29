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
- Visual target (approved by the user): `docs/prototype/Main.dc.html` (layout, copy, exact light/dark token values in `renderVals()`).
