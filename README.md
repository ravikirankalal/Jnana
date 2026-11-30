# Jnana

**Jnana** (ज्ञान, "knowledge") is a lightweight, GPU-accelerated desktop SQL
client for **PostgreSQL**, **MySQL / MariaDB** and **Oracle**, written in Rust
on [GPUI Kit](https://gpui-kit.com) — the component library on top of Zed's
GPUI framework.

> **Status: early development.** The database layer exists and is being tested
> against live servers; the desktop UI is being built now. Expect breaking
> changes. See the [prototype](docs/prototype/) for where the UI is heading.

## Why another SQL client

Most database clients are built on legacy UI toolkits: slow to start,
sluggish with large results, and opaque about what they send to your server.
Jnana aims for the opposite:

- **Fast.** Native GPU rendering, a virtualised results grid, and DB work that
  never blocks the UI thread. Pure-Rust drivers: one binary, no client
  libraries to install — **Oracle included** (no Instant Client).
- **Transparent.** An Activity log records *every* statement sent to the
  server, including the ones Jnana issues itself (schema browsing, session
  probes, cancel requests), with timing and outcome. Result headers show the
  server's type names, NULL looks different from an empty string, row-limit
  cut-offs are stated plainly, and server errors are shown verbatim
  (SQLSTATE / ORA code, detail, hint).
- **Modern and keyboard-first.** Command palette, document tabs, resizable
  panes, light and dark themes that follow the system.

## Features

| | PostgreSQL | MySQL / MariaDB | Oracle |
|---|:-:|:-:|:-:|
| Run statement at cursor / whole script | ✓ | ✓ | ✓ (incl. PL/SQL blocks ending in `/`) |
| Server-side cancel | `pg_cancel_backend` | `KILL QUERY` | `ALTER SYSTEM CANCEL SQL`¹ |
| Row limit that tells the server to stop | ✓ | ✓ | ✓ |
| Schema browser with row estimates | ✓ | ✓ | ✓ |
| TLS | ✓ | ✓ | ✓ |

¹ Needs the `ALTER SYSTEM` privilege; a privilege-free method is planned.

Planned next: streaming results (first rows paint before the fetch finishes),
SQL completion from the live schema, export to CSV / JSON / INSERTs.

## Keyboard shortcuts

`⌘` on macOS, `Ctrl` on Linux and Windows.

| Action | Shortcut |
|---|---|
| Command palette | `⌘K` |
| Preferences | `⌘;` or `⌘,` |
| Run statement at cursor | `⌘↵` |
| Run script | `⌘⇧↵` |
| Cancel running statement | `Esc` |
| New query tab / close tab | `⌘T` / `⌘W` |
| New connection | `⌘N` |
| Toggle sidebar / activity | `⌘B` / `⌘J` |

## Building

Requirements: Rust (the toolchain is pinned in `rust-toolchain.toml`; rustup
installs it automatically) and the platform libraries GPUI needs.

**Linux (Ubuntu 24.04)**

```sh
sudo apt install -y gcc g++ clang pkg-config libfontconfig-dev libwayland-dev \
  libxkbcommon-x11-dev libx11-xcb-dev libssl-dev libzstd-dev libvulkan1
```

**macOS**: Xcode Command Line Tools (`xcode-select --install`).
**Windows**: Visual Studio 2022 Build Tools with "Desktop development with C++".

Then:

```sh
cargo run --release            # build and start Jnana
```

The first build compiles GPUI and takes several minutes.

## Development

```sh
cargo check -p jnana-db        # iterate on one crate
cargo test  -p jnana-db        # unit tests
JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live   # against live servers
JNANA_LOG=debug RUST_BACKTRACE=1 target/debug/jnana     # run with logs on stderr
```

`JNANA_LOG` takes `off`, `error`, `warn` (the default), `info`, `debug` or
`trace`. Failed statements and connects are logged as warnings; `debug` adds
every statement with its timing.

Sample datasets for local servers are in [`dev/`](dev/)
(`seed_postgres.sql`, `seed_mysql.sql`, `seed_oracle.sql`). Oracle Free runs
well in Docker: `docker run -d -p 1521:1521 -e ORACLE_PASSWORD=… gvenzl/oracle-free:23-slim-faststart`.

### Layout

```
crates/
  db/           engines, sessions, cancel, introspection, activity log (no UI)
  ui/           theme, actions and key bindings, tokio bridge
  connections/  connection manager, New connection dialog
  explorer/     sidebar: connections and schema tree
  query/        query tab: SQL editor, results grid, messages
  activity/     activity log view
  app/          the `jnana` binary: window shell, palette, preferences
docs/
  DESIGN.md     design plan: task, transparency principles, tokens, layout
  OWNERSHIP.md  crate ownership and the contracts between crates
  prototype/    source of the approved UI prototype
  reference/    offline GPUI and GPUI Kit documentation for the pinned versions
```

## Built with

- [GPUI Kit](https://github.com/longbridge/gpui-kit) 0.11 (GPUI snapshot `gpui-pre` 0.3.14)
- [sqlx](https://github.com/launchbadge/sqlx) 0.9 for PostgreSQL and MySQL
- [oracle-rs](https://github.com/stiang/oracle-rs) 0.1.7, a pure-Rust Oracle
  driver, vendored with fixes in `crates/db/vendor/oracle-rs`

## License

Apache-2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE). Vendored and reference material keeps its own license
(see the `LICENSE*` files in each folder).
