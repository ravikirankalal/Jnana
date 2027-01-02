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

All three test servers in Docker, as the live tests expect them (`JNANA_ORACLE_NOPRIV=jnana_nopriv/jnana` runs the no-privilege cancel test):

```sh
docker run -d --name jnana-postgres --restart unless-stopped -p 5432:5432 \
  -e POSTGRES_PASSWORD=jnana -e POSTGRES_DB=shop postgres:16-alpine
docker run -d --name jnana-mariadb --restart unless-stopped -p 3306:3306 \
  -e MARIADB_ROOT_PASSWORD=jnana -e MARIADB_DATABASE=shop \
  -e MARIADB_USER=jnana -e MARIADB_PASSWORD=jnana mariadb:11.4
docker run -d --name oracle --restart unless-stopped -p 1521:1521 \
  -e ORACLE_PASSWORD=jnana -e APP_USER=jnana -e APP_USER_PASSWORD=jnana \
  gvenzl/oracle-free:23-slim-faststart
# once each is up (Oracle logs "DATABASE IS READY TO USE"):
docker exec -i jnana-postgres psql -q -U postgres -d shop < dev/seed_postgres.sql
docker exec -i jnana-mariadb mariadb -uroot -pjnana shop < dev/seed_mysql.sql
docker exec -i oracle sqlplus -s / as sysdba <<'SQL'
ALTER SESSION SET CONTAINER = FREEPDB1;
GRANT ALTER SYSTEM TO jnana;
GRANT SELECT ON sys.v_$session TO jnana;
CREATE USER jnana_nopriv IDENTIFIED BY jnana;
GRANT CREATE SESSION TO jnana_nopriv;
SQL
docker exec -i oracle sqlplus -s jnana/jnana@localhost:1521/FREEPDB1 < dev/seed_oracle.sql
```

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
  launch (System Settings › Privacy & Security › Open Anyway, once per
  version).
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

### Signing for in-app update

An installed Jnana only installs a release signed with the project's ed25519
key (`docs/PHASE26.md`). Once, with OpenSSL 3:

```sh
openssl genpkey -algorithm ed25519 -out jnana-update.pem
# The 32 bytes of the public key, for PUBLIC_KEY in crates/update:
openssl pkey -in jnana-update.pem -pubout -outform DER | tail -c 32 | od -An -v -tu1
```

Add the whole private file as the Actions secret `UPDATE_SIGNING_KEY` and keep
a safe copy: without it, installed apps can no longer update in place. Never
commit it. With the secret set, the release workflow also attaches
`…-macos-arm64.update` and `.update.sig`; without it, it warns and publishes a
release that the app will not offer. While `PUBLIC_KEY` is `None`, a build
says updating is off and asks GitHub nothing.

## Built with

- [GPUI Kit](https://github.com/longbridge/gpui-kit) 0.11 (GPUI snapshot `gpui-pre` 0.3.14)
- [sqlx](https://github.com/launchbadge/sqlx) 0.9 for PostgreSQL and MySQL
- [oracle-rs](https://github.com/stiang/oracle-rs) 0.1.7, a pure-Rust Oracle
  driver, vendored with fixes in `crates/db/vendor/oracle-rs`

## Further reading

- [DESIGN.md](DESIGN.md): the design plan (transparency principles, tokens, layout).
- [HLD.html](HLD.html): the high-level design, with architecture diagrams.
- [OWNERSHIP.md](OWNERSHIP.md): crate ownership and the contracts between crates.
- [testing/](testing/): the test layers (unit, headless UI, live databases).

The `PHASE*.md` documents are history: each says what was planned or built at
the time and is not rewritten.

## License

Apache-2.0, see [LICENSE](../LICENSE) and [NOTICE](../NOTICE). Vendored and reference material keeps its own license (see the `LICENSE*` files in each folder).
