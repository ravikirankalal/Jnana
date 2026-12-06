# pgAdmin 4

pgAdmin keeps its servers in the SQLite file `pgadmin4.db`. These fixtures
are SQL scripts that build one, with the `server` and `servergroup` columns
of pgAdmin's migrations (pgAdmin is under the PostgreSQL licence). The rows
were written for the reader:

- `pgadmin4-v4.sql`: SSL as columns (`ssl_mode`, `sslrootcert`), a group
  other than "Servers", a server reached by `service` only, an encrypted
  password, an SSH tunnel with a key.
- `pgadmin4-v8.sql`: pgAdmin 7 and later, libpq options in the JSON
  `connection_params`, `save_password`, `<STORAGE_DIR>` paths. The values
  follow github.com/debezium/debezium-examples `saga/servers.json`
  (Apache-2.0).

`servers.json` (pgAdmin's import and export format, 4,300 public samples,
mostly next to docker-compose files) is not read. Its fields map one to one
onto these columns (`Name`, `Group`, `Host`, `Port`, `MaintenanceDB`,
`Username`, `SSLMode`, `UseSSHTunnel`, `TunnelHost`).
