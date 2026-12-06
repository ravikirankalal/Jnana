# libpq files: `~/.pgpass`, `~/.pg_service.conf`

| Fixture | Source | Licence |
|---|---|---|
| `pgpass-commented` | github.com/rin-nas/postgresql-patterns-library `.pgpass` (comments translated, wildcard host) | MIT; sanitized |
| `pgpass-hosts` | github.com/GreenmaskIO/greenmask `playground/.pgpass` (first line); github.com/ddev/ddev `.pgpass` (`*:*:*:db:db`, studied); the escaped `\:` and `\\` line written for the reader from the libpq docs | Apache-2.0 |
| `pg_service.conf.sample` | PostgreSQL's own `src/interfaces/libpq/pg_service.conf.sample` (as vendored by github.com/yugabyte/yugabyte-db) | PostgreSQL licence; copied |
| `pg_service.conf` | github.com/pgsty/pigsty `roles/infra/templates/env/pg_service.conf.j2`: a rendered part plus an unrendered Jinja section, as a template checked in by mistake looks. Multi-host line written for the reader | Apache-2.0 / AGPL parts; rewritten by hand |
