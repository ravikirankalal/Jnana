<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/logo/jnana-lockup-horizontal-dark.svg">
  <img alt="Jnana" src="brand/logo/jnana-lockup-horizontal.svg" width="260">
</picture>

# An AI SQL client for you and your agents

**Modern, lightweight, lightning fast. Built for developers, built for agents.**

PostgreSQL · MySQL · MariaDB · Oracle

<a href="https://github.com/ravikirankalal/Jnana/releases"><img alt="Download for Mac with Apple Silicon" src="https://img.shields.io/badge/Download_for_Mac-Apple_Silicon-008342?style=for-the-badge&logo=apple&logoColor=white"></a>
<a href="https://github.com/ravikirankalal/Jnana/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/ravikirankalal/Jnana?include_prereleases&sort=semver&style=for-the-badge&label=Latest&color=1E222B"></a>

<sub>An alpha, for macOS 11 or newer on Apple Silicon. Expect rough edges.</sub>

</div>

Jnana is a desktop SQL client written in Rust. Claude Code, or another agent of yours, connects to it over MCP and works in the same window as you, where you see what it does.

You bring the agent. Jnana has no AI model or chat of its own, and sends nothing to one by itself.

## Work side by side with your agent

- **The same tabs.** An agent has terminals of its own, and can also work in your terminals, query tabs and tables. You can stop it at any moment.
- **Transparent agency.** Each step shows where it happens, with the SQL that was sent, who sent it and why. Activity keeps the list, and an agent's steps have a panel of their own.
- **Code mode.** The agent writes one short script and Jnana runs it in a sandbox, instead of being asked for each step in turn. Many steps then cost one round trip, and only the answer goes back to the model. Each step is still shown and follows the same rules.

### Connect Claude Code

1. In Jnana's Preferences, under Agents, turn on **Let agents connect**.
2. Run this once in the Terminal:

   ```sh
   claude mcp add jnana -- /Applications/Jnana.app/Contents/MacOS/jnana --mcp
   ```

3. Jnana asks whether to let the agent in. Allow it.

Other MCP clients start the same program. The [guide for agents](docs/AGENTS.md) has the rest.

### What an agent may do

- Agents are off until you turn them on, and each new one asks once.
- Reads run at once. Each write waits for your **Allow**, on Production too, unless you let that agent always write.
- On a read-only connection, writes are refused.
- An agent never sees a password. It can't trust a new server or enter a code for you.
- What an agent reads goes to its own model. You choose which agent you let in.

## Built for developers

- **The palette.** Press `⌘K` and type a few letters. It searches your tables, tabs, files, connections and past queries, and runs Jnana's commands.
- **Lightweight.** One native app, about 37 MB to download, with no browser and no Java inside.
- **No drivers to install.** PostgreSQL, MySQL, MariaDB and Oracle work as they are. Oracle needs no Instant Client.
- **Fast, because it is Rust.** Rows show up while the rest still arrive, and the window stays usable.
- **It finds what you already have.** On its first start Jnana looks for connections from DBeaver, DataGrip, pgAdmin, SQL Developer and other tools, and for databases on your computer, Docker included.
- **Paste an address.** A URL, a JDBC string, a `psql` or `mysql` command, a `.env` line or an Oracle descriptor fills in the form. SSH tunnels, jump hosts and TLS are built in, and passwords stay in the system keychain.

## For the work of every day

- **An editor that knows your database.** SQL is coloured as you type. Completion offers tables, columns and the condition of a join, and the next words from queries you ran before.
- **Scripts that save themselves.** They are plain `.sql` files in folders you choose, saved as you type.
- **Terminals.** They understand many commands of psql, the mysql client and SQL*Plus.
- **Activity.** What ran, who ran it, how long it took, and the server's own words when it failed, with the statements Jnana sends for itself.
- **Plans.** Explain shows a query's plan as a tree.
- **Results.** Find, sort, pin columns, copy and export. While a tab is open, you can open the first rows of its earlier runs again.

| Do | Keys |
|---|---|
| Open the palette | `⌘K` |
| Run the statement at the cursor, or the whole file | `⌘↵`, `⌘⇧↵` |
| Cancel what is running | `Esc` |
| New query tab, close tab | `⌘T`, `⌘W` |
| New connection | `⌘N` |
| Activity, agent activity | `⌘J`, `⌘⇧A` |
| Queries you ran | `⌘Y` |
| Table details | `⌘I` |
| Format SQL | `⌘⇧F` |

## Careful with your data

- **Changes wait for Commit.** Edit a table in place or write the `UPDATE` yourself: until you press Commit, nobody else sees the change, and Roll back undoes it. A forgotten change is undone after five minutes, or the time you set.
- **What can't wait is said first.** MySQL, MariaDB and Oracle save schema changes at once. Jnana tells you before it runs one.
- **A second look.** An `UPDATE` or `DELETE` without `WHERE` asks before it runs.
- **Read-only connections,** and marks for Production and Staging.
- **Honest about doubt.** When nobody can know whether a Commit went through, Jnana says so.

## Install

Download `Jnana-<version>-macos-arm64.zip` from the [releases](https://github.com/ravikirankalal/Jnana/releases), open it and move **Jnana.app** to your Applications folder. Apple hasn't checked Jnana, so macOS blocks the first start: open System Settings, choose Privacy & Security, and press **Open Anyway**.

Or install the newest release from the Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/ravikirankalal/Jnana/main/script/install-macos.sh | bash
```

The [script](script/install-macos.sh) compares the download with the SHA-256 published beside it and copies the app to Applications. macOS doesn't block an app that came this way; the [developer guide](docs/DEVELOPING.md#installing-on-macos) says why. Run it again to update.

There are no builds for Intel Macs, Windows or Linux. The [notes of each release](docs/releases) say what is new and what doesn't work yet.

## Build it yourself

You need Rust and a few platform libraries, which the [developer guide](docs/DEVELOPING.md) lists. It also covers tests, local databases and the layout of the code.

```sh
git clone https://github.com/ravikirankalal/Jnana
cd Jnana
cargo run --release
```

## Open source

Jnana is free, with every feature, under the Apache License 2.0: see [LICENSE](LICENSE) and [NOTICE](NOTICE). There is no paid version, no account and no tracking. It checks GitHub for updates, which you can turn off, and sends a crash report only if you agree.

Something wrong? [Report it here](https://github.com/ravikirankalal/Jnana/issues), or use Report a problem in the app.

The name is Sanskrit, ज्ञान, and means knowledge. It is also written Gnana.
