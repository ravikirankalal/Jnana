# MySQL Workbench

Twenty connections in nine files were studied, from Workbench 6.3 to 8.0 on
Linux and macOS. Every real one used the `native` driver with `useSSL` 1.

| Fixture | What it shows | Source | Licence |
|---|---|---|---|
| `linux-6.3-minimal` | Only `hostName`/`port`/`userName` in `parameterValues`; `server_instances.xml` linking a connection by id | github.com/susantp/ubuntuHomeApache `connections.xml`, `server_instances.xml` | none stated; rewritten by hand |
| `linux-8.0` | Mixed minimal and full parameter sets, `owner` links | github.com/mfthomps/Labtainers | rewritten by hand |
| `macos-8.0` | macOS pointers (`0x6000…`), upper-case ids, `DbSqlEditor:LastDefaultSchema`, `lastConnected`, `serverVersion`, RDS host names | github.com/johnrusch/.dotfiles | none stated; rewritten by hand |
| `merge-conflict` | A file committed with `<<<<<<<`/`=======`/`>>>>>>>` markers and a `key=""` entry | github.com/MhmedRjb/smallprojects | rewritten by hand. In the source the stashed side was an empty list. Here it repeats one connection, so the test covers a connection on both sides |
| `ssh-ssl` | `native_sshtun` with `sshHost` host:port and a key, a leftover `sshHost` on a plain TCP connection, `useSSL` 3 with `sslCA`, `native_socket` | written for the reader (no public file had SSH or SSL set) from Workbench's parameter names | — |

Other samples looked at: github.com/velsuripoornima/stackroute-data,
github.com/soyscalderon/PIA_BD, github.com/Lucasgarciamdz/BD2,
github.com/rokyed/school-projects.
