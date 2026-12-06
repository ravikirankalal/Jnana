# Azure Data Studio

`settings.json`: `datasource.connectionGroups` (ROOT plus a child group with
`parentId`, `color`, `description`) and `datasource.connections` with a
PostgreSQL (`PGSQL`) and a SQL Server (`MSSQL`) connection, plus `/* */`
comments and a trailing comma. Follows github.com/nielsberglund/dotfiles
`ads/settings.json` (the PGSQL connection), github.com/haled/emacs_scripts
`settings.json` (groups, MSSQL) and github.com/egunadi/shellscripts. No
licences stated, so the file was rewritten by hand. The PGSQL connection was
moved into the child group so the test covers nesting.
