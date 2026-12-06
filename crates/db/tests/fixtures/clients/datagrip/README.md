# DataGrip and the JetBrains IDEs

| Fixture | Layout | Source | Licence |
|---|---|---|---|
| `idea-2013-inline` | Pre-2016 single file: `user-name` and scrambled `user-password` in `dataSources.xml`, inline `ssh-properties` with a scrambled `password`, `default-schemas` | github.com/jacqueline-homan/wordpress_MBS `.idea/dataSources.xml` | none stated; rewritten by hand |
| `idea-2014-product` | `product`/`version` attributes on `data-source`, no `driver-ref`, a disabled tunnel with `remote-host`/`local-port` | github.com/RaSiel93/BookWorm `.idea/dataSources.xml`; the Derby entry after github.com/alexff91/analytics | none stated; rewritten by hand |
| `idea-2019-inline-ssh` | `dataSourceStorageLocal` with inline `ssh-properties`: key file under `$PROJECT_DIR$`, or `auth-type` PASSWORD | github.com/wikimedia/mediawiki-vagrant `.idea/dataSources.local.xml`; github.com/zhangxu0307/face-id-backend `.idea/dataSources.local.xml`. The `dataSources.xml` beside them was written for the reader | rewritten by hand |
| `idea-2021-multifile` | Multifile model: URL in the shared file, user and schema scope in the local file (`created-in="IU-212…"`) | github.com/ncsa/security-lib `.idea` files | rewritten by hand |
| `idea-2024-ssl` | `ssl-config` with a Windows `ca-cert` and mode REQUIRE; scopes `@` and `negative="1"` | github.com/tashkazi/MediPath `dataSources.local.xml` | none stated; rewritten by hand |
| `idea-2025-mariadb` | MariaDB driver, `jdbc-additional-properties` for Kubernetes, `ssh-config-id` | github.com/ErdbeerbaerLP/SMMDB `.idea` files | rewritten by hand |
| `datagrip-2025` | DataGrip 2025.3 (`created-in="DB-253…"`), `ssh-config-id`, database-level scope | github.com/bebert64/nix-configs DataGrip project | rewritten by hand |
| `options-global` | The IDE-wide list, `<application><component name="dataSourceStorage">` | github.com/akalongman/phpstorm-settings-lp `options/dataSources.xml`; SQL Server entry written for the reader | rewritten by hand |
| `options-ssh` | `sshConfigs.xml`: `authType` PASSWORD and OPEN_SSH, none (a key), Windows `keyPath`, `$USER_HOME$`, `connectionConfig` JSON, child `<option>` elements | github.com/TonyChen-SH/phpstorm-setting, github.com/iMMAP/phpstorm, github.com/datavistics/pycharm-settings `sshConfigs.xml` | rewritten by hand |

Fourteen `dataSources*.xml` files and four `sshConfigs.xml` files were
studied in all, covering IDE builds from 2013 to DataGrip 2025.3.

The scrambled passwords: each UTF-16 unit is XORed with 0xDFAA and written as
four hex digits (`dfcbdfc8…` is `abstract`). The values here encode
`fixture-db-pw`, `fixture-ssh-pw` and `abstract`.

Not seen in any real file: `group-name` (DataGrip folders). It appears only
in other importers' made-up fixtures, so its test is written for the reader.
