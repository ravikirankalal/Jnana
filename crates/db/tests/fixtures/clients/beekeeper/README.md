# Beekeeper Studio

`app-db.sql` builds Beekeeper's `app.db` with the `saved_connection` and
`connection_folder` columns that Beekeeper Studio's migrations create
(Beekeeper is GPL-3.0; only the column names are used). The rows were
written for the reader: a folder, MariaDB with SSL and
`sslRejectUnauthorized`, SSH by key through a bastion (`sshBastion*`),
SQLite (skipped) and Redshift. No public `app.db` was found (it is a binary
SQLite file kept in the user's settings folder).
