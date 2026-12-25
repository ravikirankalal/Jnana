# Real-world client settings files

Each folder holds settings files as the tools themselves write them, found
in public repositories (dotfiles, committed `.idea` and `.vscode` folders,
tools' own samples and test fixtures). `crates/db/src/found/fixtures.rs`
runs the readers on them.

The rules every file here follows:

- **Sanitized.** Every real host name, user, password, IP address and
  company name is replaced with a neutral value (`example.com`, `198.51.100.x`,
  `fixture-pw`). No real credential is kept, not even ones that had already
  leaked. Scrambled or encrypted passwords are swapped for made-up values in
  the same encoding.
- **Structure kept.** Element and key order, attributes, empty elements,
  odd quirks (merge-conflict markers, trailing commas, templates left
  unrendered) are as found.
- **Licences.** Most sources state no licence. Those files were rewritten by
  hand from their structure, not copied. A file is copied (then sanitized)
  only when its licence allows it, and the README in each folder says which.
- **Made for the reader.** A few entries had no real sample (noted as
  "written for the reader" in the folder's README). They follow the tool's
  documented field names.

## Files the tools wrote, and official templates

Made on 25 Dec 2026 in throwaway containers from the official images and
packages, with made-up hosts, users and passwords (nothing replaced after,
except where said). `tests/found_scan.rs` puts them, with many of the files
above, into one home folder and runs the public scan on it.

| Fixture | How it was made | Licence |
|---|---|---|
| `dbeaver/desktop-26` | DBeaver CE 26.3.1 (`dbeaver.io` tarball), connections saved by its own `-con … save=true`. The user names and the password are only in its encrypted `credentials-config.json` (base64 here) | own data |
| `pgadmin/pgadmin4-v9.sql` | pgAdmin 9.20 (`dpage/pgadmin4`), `setup.py setup-db` and `load-servers`; the database dumped by hand | PostgreSQL licence (schema), own rows |
| `mysql/mylogin.cnf.b64` | `mysql_config_editor` 8.4.13 (`mysql-community-client` on `oraclelinux:9`), four login paths | own data |
| `oracle/sqlcl-26` | SQLcl 26.3, `connmgr import` of a made-up SQL Developer export; the wallets (`credentials.sso`) left out | own data |
| `pgcli/config-first-start` | pgcli 4.7.1's config as first start writes it, cut to the parts around `[alias_dsn]`; one alias added by hand, as users do | BSD-3-Clause |
| `mycli/myclirc-first-start` | the same for mycli 2.34.0 | BSD-3-Clause |
| `shell-history/*` | typed into bash 5.2 (with `HISTTIMEFORMAT`), zsh 5.9 (`EXTENDED_HISTORY`) and fish 4.0.2 | own data |
| `ssh/config`, `ssh/config.d/work` | written after ssh_config(5) and read back with OpenSSH's `ssh -G`; the OrbStack `Include` line is the one OrbStack adds | own data |
| `oracle/tns/ifile` | written after Oracle Net's `IFILE` parameter (no free official client to make one) | own data |
| `project-files/laravel.env.example` | github.com/laravel/laravel 12.x `.env.example` | MIT; copied |
| `project-files/laravel.env` | the same, cut down, with its `DB_*` lines filled in as a user does | MIT |
| `project-files/sail-compose.yaml`, `sail.env` | github.com/laravel/sail 1.x `stubs/pgsql.stub` and the `.env` lines Sail uses | MIT |
| `project-files/petclinic-compose.yml` | github.com/spring-projects/spring-petclinic `docker-compose.yml` | Apache-2.0; copied |
| `project-files/awesome-compose.yaml` | github.com/docker/awesome-compose `nginx-golang-postgres/compose.yaml` | CC0; copied |
| `project-files/rails-database.yml` | `rails new -d postgresql` with Rails 8.1.4, comments removed, app name changed to `shop` | MIT |
| `project-files/prisma.env` | `npx prisma init` with Prisma 7.10 (6.19 writes the same); the API key replaced | Apache-2.0 |

## Settings files people published

Repository metadata could not be read from this environment, so the
licences named in the folders' READMEs are the projects' well-known
licences, not checked file by file. Except for the four marked "copied"
(SAP's olingo `data-sources.json` under Apache-2.0, Oracle's
db-appdev-vm sample under UPL, PostgreSQL's own `pg_service.conf.sample`,
usql's MIT samples), every file was typed in again by hand from its
structure with neutral values. So no file depends on the licence being
right.
