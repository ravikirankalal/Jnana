# DbVisualizer

| Fixture | What it shows | Source | Licence |
|---|---|---|---|
| `config70/dbvis.xml` | DbVisualizer 9 (2013): `<UrlVariables><Driver>` holding the driver name as text and the variables, `<SshSettings>`, `<Objects>` listing the same `<Database id>` again, a generic (Solr) entry with a `<Url>` | github.com/ronzalo/mac_os_x_config `.dbvis/config70/dbvis.xml`; Solr entry after github.com/risdenk/solrj-jdbc-testing | none stated; rewritten by hand, trimmed to the parts the reader uses |
| `config232/dbvis.xml` | DbVisualizer 23: `config232` folder, `DriverId`, `<Driver DriverId=… TemplateId=…>`, `<Notes />`, `<AutoDetectType>` | github.com/nicocossiom/dotfiles `Mackup/.dbvis/config232/dbvis.xml` | none stated; rewritten by hand, trimmed |

No real file had SSH turned on or used folders. DbVisualizer's folders are
`<Folder>` elements under `<Objects>`, and Jnana does not read them yet.
