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

## Installing on macOS

`script/install-macos.sh` installs or updates the latest release:

```sh
curl -fsSL https://raw.githubusercontent.com/ravikirankalal/Jnana/main/script/install-macos.sh | bash
script/install-macos.sh --version 0.1.0-alpha.7   # a specific release
script/install-macos.sh --dest ~/Applications --open
```

It downloads `Jnana-<version>-macos-arm64.zip` from the GitHub release with
`curl`, compares its SHA-256 with the `.sha256` file published beside it
(and refuses to install on a mismatch), checks the code signature, quits a
running Jnana, and copies Jnana.app into `/Applications` (or `~/Applications`
when `/Applications` is not writable).

Why no Gatekeeper prompt: macOS quarantines a file only when the app that
downloaded it asks for that. Browsers, Mail and AirDrop do; `curl` does not.
Gatekeeper checks only quarantined apps, so the installed app opens directly.
The script never removes a quarantine flag. Releases are signed ad hoc
(required for arm64), not with an Apple Developer ID, which means:

- A zip downloaded in a browser is quarantined, and macOS blocks its first
  launch (right-click → Open, once per version).
- Each version has a new code identity, so the first time an updated Jnana
  reads a saved password the Keychain asks once; choose "Always Allow".

Removing both would need Developer ID signing and Apple notarization (Apple
Developer Program, $99/year), which the project does not use.

## Releasing

Releases are built by `.github/workflows/release-macos.yml` on a `macos-15`
runner (Apple Silicon, `aarch64-apple-darwin`).

1. Set `version` in the root `Cargo.toml` (e.g. `0.1.0-alpha.8`) and commit.
2. Start the workflow, one of:
   - push a tag: `git tag v0.1.0-alpha.8 && git push origin v0.1.0-alpha.8`;
   - publish a release in the GitHub UI with that tag;
   - Actions → Release (macOS) → Run workflow, with the version and
     "publish" ticked (unticked builds the zip as a workflow artifact only).
3. The workflow builds `cargo build --release --locked -p jnana`, runs
   `script/bundle-macos.sh` (Jnana.app with `brand/icons/macos/Jnana.icns`,
   Info.plist, ad-hoc signature) and attaches
   `Jnana-<version>-macos-arm64.zip` and its `.sha256` to the release.
   Versions containing `-` are marked as pre-releases.

The version in the tag (without `v`) is what the app bundle reports; keep it
equal to `Cargo.toml`. The install script picks the newest release,
pre-releases included, and relies on the asset names above, so keep them.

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
