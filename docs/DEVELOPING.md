# Developing Jnana

How to build, run and test Jnana from source. For what Jnana is and does, see the [README](../README.md).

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

## Running and testing

```sh
cargo check -p jnana-db        # iterate on one crate
cargo test  -p jnana-db        # unit tests
JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test live   # against live servers
JNANA_LOG=debug RUST_BACKTRACE=1 target/debug/jnana     # run with logs on stderr
```

`JNANA_LOG` takes `off`, `error`, `warn` (the default), `info`, `debug` or
`trace`. Failed statements and connects are logged as warnings; `debug` adds
every statement with its timing.

Sample datasets for local servers are in [`dev/`](../dev/)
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

## Further reading

- [DESIGN.md](DESIGN.md): the design plan (transparency principles, tokens, layout).
- [HLD.html](HLD.html): the high-level design, with architecture diagrams.
- [OWNERSHIP.md](OWNERSHIP.md): crate ownership and the contracts between crates.
- [testing/](testing/): the visual regression suite.

## License

Apache-2.0, see [LICENSE](../LICENSE) and [NOTICE](../NOTICE). Vendored and reference material keeps its own license (see the `LICENSE*` files in each folder).
