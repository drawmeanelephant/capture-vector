# MkDocs emit report

Proposed Boris Markdown under `content/`. Source is never modified; no plugin, hook, or Python tag is executed. Nested `nav:` is flattened to Trunk + Satellite pages (a Satellite never parents another Satellite).

| Field | Value |
| --- | --- |
| Root | `/CAPTURE_ROOT/src/mini-mkdocs` |
| Config SHA-256 | `9437941d3c1d4d955a67bc448bbec49fbef827babcfbc80d49f9799bea8144f8` |

## Pages

| Id | Role | Parent | Source | Title source | Class |
| --- | --- | --- | --- | --- | --- |
| `about` | trunk |  | `about.md` | h1 | transformed |
| `guide/advanced/deep` | satellite | `guide/index` | `guide/advanced/deep.md` | front_matter | human_review |
| `guide/index` | trunk |  | `guide/index.md` | front_matter | transformed |
| `guide/setup` | satellite | `guide/index` | `guide/setup.md` | front_matter | transformed |
| `index` | trunk |  | `index.md` | front_matter | transformed |
| `orphan` | unlisted_trunk |  | `orphan.md` | front_matter | transformed |
| `reference/index` | trunk |  | `reference/README.md` | h1 | transformed |
| `reference/api` | satellite | `reference/index` | `reference/api.md` | front_matter | human_review |

## Needs review

| Page | Line | Construct | Detail |
| --- | ---: | --- | --- |
| `guide/advanced/deep.md` | 15 | admonition \!\!\!\/\?\?\? with no Aside kind | kind \"abstract\" not re\-typed\; review comment \+ plain body |
| `reference/api.md` | 10 | pymdownx tabbed block \=\=\= \"Label\" | tab \"Request\" → sequential \<Details\>\; tab\-group exclusivity lost |
| `reference/api.md` | 16 | pymdownx tabbed block \=\=\= \"Label\" | tab \"Response\" → sequential \<Details\>\; tab\-group exclusivity lost |
| `reference/api.md` | 28 | snippet \-\-8\<\-\- missing target | snippets\/missing\.md not found\; review marker left in place |

## Includes and assets

| Kind | Source | Output |
| --- | --- | --- |
| include | `snippets/shared.md` | `content/includes/snippets/shared.md` |
| asset | `img/hero.png` | `content/index.assets/img/hero.png` |

Every transform is listed in `report.json` (`events`). Lab provenance is not Boris frontmatter: dropped front matter lives in `provenance_manifest.json`. See `docs/contracts/mkdocs.md`.
