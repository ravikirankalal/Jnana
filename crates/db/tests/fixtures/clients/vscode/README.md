# VS Code: SQLTools and Microsoft's PostgreSQL extension

| Fixture | What it shows | Source | Licence |
|---|---|---|---|
| `project/.vscode/settings.json` | SQLTools in a project's workspace settings: `"ssh": "Disabled"` with a leftover `sshOptions`, `askForPassword`, `mysqlOptions`, `pgOptions`, CockroachDB through `connectString`, `group` | github.com/hajdu-patrik/ARSM, github.com/MarwanMohamed02/Library-Management-System (its `connectString` held a live-looking password; replaced), github.com/Kaden-Beck/mtg-app, github.com/Norrun/gator; the SSH entry, `group` and the SQLite entry written for the reader from SQLTools' settings schema | rewritten by hand |
| `pgsql-extension/settings.json` | `pgsql.connections` and `pgsql.serverGroups` (default group "Servers" with `isDefault`), `port` as text or absent, `profileName`, `sslmode`, the extension's `{{put-server-name-here}}` template, a trailing comma | github.com/epoweripione/dotfiles, github.com/SpreadSheets600/Dotfiles, github.com/miguelmota/dotfiles | rewritten by hand |

Microsoft's MSSQL extension (`mssql.connections`) is SQL Server only and not
read. The Oracle SQL Developer extension for VS Code saves its connections
like SQLcl, in `~/.dbtools/connections` (see `oracle/`).
