# Local reference library

Offline copies of the documentation for the exact UI stack Jnana builds on, so
we (and coding agents) can check APIs without guessing from memory.

| Folder | What | Source / version |
|---|---|---|
| `gpui/` | GPUI README, guides (`guides/`), concept docs (`concepts/`), all official examples (`examples/`), and `API-INDEX.md` — every public item with its doc summary and source line | crate `gpui-pre` 0.3.14 (snapshot of `zed@f126950`), the exact GPUI that gpui-kit 0.11.0 pins |
| `gpui-kit/` | GPUI Kit architecture, styling & motion, accessibility testing, and per-component docs (`component/`), base primitives (`base/`), guides (`docs/`), shell (`shell/`) | `longbridge/gpui-kit` tag `v0.11.0` (`e97fe43`) |
| `../../.claude/skills/gpui-kit*` | GPUI Kit's own agent skills: Coding Guides, Design Guides, GPUI mechanics references | same tag |

Full rustdoc HTML (searchable, every signature) is generated locally:
`script/gen-gpui-reference.sh` → `target/doc/gpui/index.html`.

When bumping gpui-kit, refresh these folders from the matching tag and keep
the pins in `Cargo.toml` in sync. Licenses: Apache-2.0 (code/docs), see each folder.
