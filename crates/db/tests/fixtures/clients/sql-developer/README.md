# Oracle SQL Developer

Studied: five `connections.json` files (versions 22.2, 23.1, 24.3 and an
export with 449 connections) and two `connections.xml` files (SQL Developer 4
and JDeveloper's format).

| Fixture | What it shows | Source | Licence |
|---|---|---|---|
| `connections-24.3.json` | BASIC with `serviceName`, `SavePassword` false, `Connection-Color-For-Editors` | github.com/emrecalbudak/yetgim_sql_project `system24.3.1.347.1826/o.jdeveloper.db.connection/connections.json` | none stated; rewritten by hand |
| `connections-23.1-sid.json` | BASIC with `sid`, a saved (encrypted) password, a SYSDBA role | github.com/jjpumpkin/SQL-Developer `system23.1.0.097.1607/…` | none stated; rewritten by hand; role written for the reader |
| `connections-folders.json` | `ADVANCED` (a whole `DESCRIPTION` in `customUrl`, with a stray space), `TNS` (the alias in `customUrl`), `NAV_FOLDER` (form-encoded, `Dev+%2F+Test/V01`), `ConnName`, `ExportPasswordMode` | github.com/charlesajah/sky_stuff `SQLDEV_connections.json` | none stated; rewritten by hand |
| `connections-4.x.xml` | `<References>` with `<StringRefAddr addrType>` per setting | github.com/oracle-samples/db-appdev-vm `upload/runTimeSQLDeveloperConnections.xml`; second entry after github.com/ministryofjustice/modernisation-platform-ami-builds | first: UPL 1.0, copied and sanitized; second: MIT, sanitized |

Also studied: github.com/vit100-trader/dev-workstation-setup and
github.com/wilo01/Dotfiles.
