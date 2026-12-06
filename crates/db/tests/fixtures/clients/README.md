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

Repository metadata could not be read from this environment, so the
licences named in the folders' READMEs are the projects' well-known
licences, not checked file by file. Except for the four marked "copied"
(SAP's olingo `data-sources.json` under Apache-2.0, Oracle's
db-appdev-vm sample under UPL, PostgreSQL's own `pg_service.conf.sample`,
usql's MIT samples), every file was typed in again by hand from its
structure with neutral values. So no file depends on the licence being
right.
