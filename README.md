<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/applications/readme-header-dark.png">
  <img alt="Jnana: a fast, native SQL client that shows you everything it does. PostgreSQL, MySQL / MariaDB, Oracle." src="brand/applications/readme-header-light.png" width="100%">
</picture>

One small binary: no client libraries, no JVM, no Electron.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/showcase/hero-dark.png">
  <img alt="Jnana: schema tree, a SQL query and its results" src="docs/screenshots/showcase/hero-light.png" width="100%">
</picture>

</div>

Jnana (ज्ञान, "knowledge") is a desktop SQL client written in Rust and drawn on the GPU. It starts quickly, streams results as they arrive, and treats your production database with care: it tells you what it sent, what it is about to send, and what happened when a connection dropped.

## Install

<div align="center">

<a href="https://github.com/ravikirankalal/Jnana/releases"><img alt="Download for macOS" src="https://img.shields.io/badge/Download_for_macOS-Apple_Silicon-2D56C8?style=for-the-badge&logo=apple&logoColor=white"></a>
<a href="https://github.com/ravikirankalal/Jnana/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/ravikirankalal/Jnana?include_prereleases&sort=semver&style=for-the-badge&label=Latest&color=1E222B"></a>

<sub>Alpha builds for macOS 11 or later on Apple Silicon (M1 and newer). Expect rough edges.</sub>

</div>

### macOS

Paste this into Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/ravikirankalal/Jnana/main/script/install-macos.sh | bash
```

- **Installs** Jnana.app in Applications, from the latest release.
- **Checks** the download against the SHA-256 published with the release.
- **Opens** straight away, with no trip to System Settings → Privacy & Security.
- **Updates** when you run the same command again.

<details>
<summary><b>Download manually instead</b></summary>
<br>

1. Download `Jnana-<version>-macos-arm64.zip` from the [latest release](https://github.com/ravikirankalal/Jnana/releases).
2. Unzip it and move **Jnana.app** to Applications.
3. Jnana is not notarized by Apple, so macOS blocks the first launch of a browser download: right-click Jnana.app, choose **Open**, then **Open** again. This is needed once per version.

</details>

<details>
<summary><b>How does the script avoid the security prompt?</b></summary>
<br>

macOS marks a download as quarantined only when the app that downloaded it asks for that. Browsers, Mail and AirDrop do; `curl` does not, and Gatekeeper only checks quarantined apps. The script never removes a quarantine flag or changes a security setting. It is [short and readable](script/install-macos.sh); see [docs/DEVELOPING.md](docs/DEVELOPING.md#installing-on-macos) for details.

</details>

### Linux, Windows and Intel Macs

No release builds yet. Build from source with Rust:

```sh
git clone https://github.com/ravikirankalal/Jnana
cd Jnana
cargo run --release
```

[docs/DEVELOPING.md](docs/DEVELOPING.md) lists the platform libraries to install first, and covers tests, local databases and the code layout.

## Why Jnana

**Native and fast.** The whole interface is GPU-rendered with [GPUI](https://www.gpui.rs), the framework behind the Zed editor. The results grid is virtualised: the first rows paint immediately while the rest stream in. Database work never blocks the window.

**Nothing hidden.** Every statement Jnana sends is in the Activity log, including the ones it runs for itself to browse the schema or set up a session. Server errors appear verbatim with their SQLSTATE or ORA code. When a row limit cuts a result short, it says so.

**Careful with production.** Tag a connection as Production and writes wait for an explicit Commit, with an auto-rollback timer as a backstop. Edits made in the grid are shown as the exact SQL, with bound values, before anything runs.

**Three engines, nothing to install.** Pure-Rust drivers for PostgreSQL, MySQL, MariaDB and Oracle. Oracle works without Instant Client.

## Highlights

### Edit data, then Commit or Roll back

Change a cell and the statement runs at once, in one transaction, with every value as a bind variable (`$1`, `?` or `:1`, as the engine expects). Nothing is written until you press Commit; Roll back puts the rows back. If any edit fails, the whole transaction rolls back and what you typed is kept, to run again or forget. Every statement is in Activity.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/showcase/review-edits-dark.png">
  <img alt="Review dialog showing two UPDATEs with their bound values" src="docs/screenshots/showcase/review-edits-light.png" width="100%">
</picture>

### See every statement, including Jnana's own

The Activity log (⌘J) records the last 5,000 statements sent to the server with their timing and outcome, tagged as yours or Jnana's (schema browsing, session setup, cancels). Nothing reaches your database without appearing here.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/showcase/activity-dark.png">
  <img alt="Activity log listing your statements and Jnana's own catalog queries, with timings" src="docs/screenshots/showcase/activity-light.png" width="100%">
</picture>

### Guardrails for production

- **Environment tags.** Production, Staging, Development or Local, visible on every tab.
- **Confirm commits.** Writes stay in an open transaction until you Commit or Roll back; a countdown rolls back automatically after 5 minutes (configurable).
- **Read-only connections.** Enforced by the server on PostgreSQL and MySQL as well as by Jnana's own check.
- **A second look before risky statements.** `UPDATE` or `DELETE` without `WHERE`, DDL that commits implicitly, and `EXPLAIN ANALYZE` of a write outside a transaction.
- **Honest recovery.** If the connection drops, Jnana reconnects on next use and tells you plainly: "Your last statement did not run", or "Outcome unknown" when it can't know. It never retries a statement by itself.
- **No surprise connects.** Restored tabs never connect to Production until you ask.

### A session per tab

On connections with Confirm commits, each query tab gets its own session and transaction, up to a limit you set, so a transaction in one tab never leaks into another. Group tabs to share a session when you want them to.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/showcase/sessions-per-tab-dark.png">
  <img alt="Three query tabs on a Production connection, each with its own session, and the session list" src="docs/screenshots/showcase/sessions-per-tab-light.png" width="100%">
</picture>

### Query plans you can read

Explain as a tree with estimated against actual rows, cost and time, or as the server's raw output. PostgreSQL `EXPLAIN (ANALYZE, BUFFERS)`, MySQL `EXPLAIN ANALYZE`, MariaDB `ANALYZE FORMAT=JSON` and Oracle `PLAN_TABLE`.

<img alt="Query plan tree with estimated and actual rows, cost and time" src="docs/screenshots/showcase/explain-analyze-light.png" width="100%">

### One client for all three

<table>
<tr>
<td width="33%"><img alt="PostgreSQL" src="docs/screenshots/showcase/hero-light.png"></td>
<td width="33%"><img alt="MariaDB" src="docs/screenshots/showcase/mariadb-result-light.png"></td>
<td width="33%"><img alt="Oracle" src="docs/screenshots/showcase/oracle-result-light.png"></td>
</tr>
<tr><td align="center">PostgreSQL</td><td align="center">MySQL / MariaDB</td><td align="center">Oracle, no Instant Client</td></tr>
</table>

### Built for the keyboard

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/showcase/palette-dark.png">
  <img align="right" alt="Command palette searching tables and commands" src="docs/screenshots/showcase/palette-light.png" width="45%">
</picture>

- **Command palette** (⌘K) for tables, scripts, commands and connections.
- **Completion** from the live schema, including columns through aliases.
- **Statement gutter**: run any statement by number (⌘1–⌘9) or from the cursor (⌘↵).
- **Scripts are real `.sql` files**, autosaved per connection.
- **History** (⌘Y) of everything you ran, searchable.
- **Find in results** (⌘F), pinned columns, copy as CSV, TSV, JSON, Markdown or `INSERT`s, export to file.
- **Inspector** (⌘I) with columns, indexes, constraints and DDL.

<br clear="right">

### Connect from anything

Paste a URL, a JDBC string, a `psql` or `mysql` command line, a `.env` line or an Oracle descriptor, and Jnana fills in the form. It finds local databases (including Docker containers), reads `tnsnames.ora`, tunnels over SSH with jump hosts, and supports TLS with certificate verification and client certificates. Passwords live in the system keychain.

## How it compares

| | **Jnana** | DBeaver Community | DataGrip | TablePlus | pgAdmin |
|---|---|---|---|---|---|
| Built with | Rust, GPU-rendered | Java (Eclipse) | Java (IntelliJ) | Native (Swift / C#) | Python, web UI |
| License | Apache-2.0 | Apache-2.0 | Proprietary | Proprietary | PostgreSQL |
| Price | Free | Free | Free for non-commercial use, otherwise paid | Free tier limited to 2 tabs, otherwise paid | Free |
| PostgreSQL, MySQL and Oracle | ✓ | ✓ | ✓ | ✓ | PostgreSQL only |

DBeaver and DataGrip support many more databases and have far larger feature sets; Jnana focuses on three engines and on being quick, transparent and safe with them.

## Keyboard shortcuts

`⌘` on macOS, `Ctrl` on Linux and Windows.

| Action | Shortcut |
|---|---|
| Command palette | `⌘K` |
| Run statement at cursor / whole script | `⌘↵` / `⌘⇧↵` |
| Cancel running statement | `Esc` |
| New query tab / close tab | `⌘T` / `⌘W` |
| New connection | `⌘N` |
| Toggle sidebar / Activity | `⌘B` / `⌘J` |
| History / Inspector | `⌘Y` / `⌘I` |
| Format SQL | `⌘⇧F` |
| Preferences | `⌘,` |

## License

Apache-2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE).
