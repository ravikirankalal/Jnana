# DBeaver (`.dbeaver/data-sources.json`)

| Fixture | Source | Licence |
|---|---|---|
| `project-24` | github.com/SAP/olingo-jpa-processor-v4 `jpa/.dbeaver/data-sources.json` (DBeaver 23–24, PostgreSQL, MySQL and SAP HANA) | Apache-2.0; copied (holds only localhost and defaults) |
| `mariadb-23` | github.com/wallsified/IT_Ticket_System `.dbeaver/.data-sources.json.bak` (driver id `mariaDB` in mixed case) | none stated; rewritten by hand (identical, as it holds only defaults) |

Also studied: github.com/kirya522/medium-posts (`virtual-model-id`,
`@dbeaver-show-non-default-db@`). The DBeaver importer's own tests
(`import/dbeaver/tests.rs`) cover SSH, folders and credentials. DBeaver 5
and older wrote `.dbeaver-data-sources.xml`, which Jnana does not read (58
public samples, all 2015–2018).
