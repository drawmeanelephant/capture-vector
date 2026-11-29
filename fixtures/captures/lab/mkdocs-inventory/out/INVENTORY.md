# MkDocs inventory

Read-only `mkdocs.yml` + docs tree scan. Source is never modified; no plugin, hook, or Python tag is executed.

| Field | Value |
| --- | --- |
| Root | `/CAPTURE_ROOT/src/mini-mkdocs` |
| Config | `mkdocs.yml` |
| Config SHA-256 | `9437941d3c1d4d955a67bc448bbec49fbef827babcfbc80d49f9799bea8144f8` |
| Docs dir | `docs` |

## Dispositions

| Construct | Class | Count |
| --- | --- | ---: |
| mkdocs.yml config keys | unsupported | 6 |
| !!python YAML tags | unsupported | 1 |
| nav: entry - Title: page.md | transformed | 4 |
| nav: entry - page.md (bare) | transformed | 3 |
| nav: section with own page | transformed | 2 |
| nav: section without own page | transformed | 1 |
| nav: entry three or more levels deep | transformed | 1 |
| nav: external link | transformed | 1 |
| page not in nav | transformed | 1 |
| relative .md page link | transformed | 10 |
| heading anchor #fragment | transformed | 3 |
| inline image under docs/ | transformed | 1 |
| front matter title | exact | 6 |
| front matter tags | exact | 4 |
| other front matter keys | unsupported | 0 |
| admonition !!!/??? with Aside kind | transformed | 3 |
| admonition !!!/??? with no Aside kind | human_review | 1 |
| pymdownx tabbed block === "Label" | human_review | 2 |
| snippet --8<-- present target | transformed | 1 |
| snippet --8<-- missing target | human_review | 1 |
| index.md as section index | transformed | 1 |
| README.md as section index | transformed | 1 |
| mkdocs plugins/macros/Python hooks | unsupported | 1 |

## Config

| Group | Entries |
| --- | --- |
| Top-level keys | `markdown_extensions`, `nav`, `plugins`, `site_description`, `site_name`, `site_url`, `theme` |
| Plugins | `search` |
| Markdown extensions | `admonition`, `pymdownx.details`, `pymdownx.snippets`, `pymdownx.tabbed` |
| Python YAML tags (unsupported, never evaluated) | `!!python/name:material.extensions.emoji.twemoji` |

## Nav

| Depth | Kind | Title | Target | Notes |
| ---: | --- | --- | --- | --- |
| 1 | page | Home | `index.md` |  |
| 1 | page |  | `about.md` |  |
| 1 | section | Guide |  | has own page |
| 2 | page |  | `guide/index.md` |  |
| 2 | page | Setup | `guide/setup.md` |  |
| 2 | section | Advanced |  | no own page |
| 3 | page | Deep Dive | `guide/advanced/deep.md` |  |
| 1 | section | Reference |  | has own page |
| 2 | page |  | `reference/README.md` |  |
| 2 | page | API | `reference/api.md` |  |
| 1 | external | Example | `https://example.com/` |  |

## Pages

| Path | In nav | Title | Front matter keys |
| --- | --- | --- | --- |
| `about.md` | yes |  |  |
| `guide/advanced/deep.md` | yes | Deep Dive | `title` |
| `guide/index.md` | yes | Guide Section | `tags`, `title` |
| `guide/setup.md` | yes | Setup | `tags`, `title` |
| `index.md` | yes | Mini MkDocs Home | `tags`, `title` |
| `orphan.md` | no | Orphan Page | `title` |
| `reference/README.md` | yes |  |  |
| `reference/api.md` | yes | API | `tags`, `title` |

## Links

| Page | Line | Kind | Target | Resolved | Status |
| --- | ---: | --- | --- | --- | --- |
| `about.md` | 5 | page | `index.md` | `index.md` | ok |
| `guide/index.md` | 10 | page | `setup.md` | `guide/setup.md` | ok |
| `guide/setup.md` | 16 | page | `index.md` | `guide/index.md` | ok |
| `guide/setup.md` | 16 | page | `../index.md` | `index.md` | ok |
| `index.md` | 8 | page | `guide/setup.md` | `guide/setup.md` | ok |
| `index.md` | 9 | page | `reference/api.md` | `reference/api.md` | ok |
| `index.md` | 9 | page | `guide/advanced/deep.md#deep-details` | `guide/advanced/deep.md` | ok |
| `index.md` | 10 | anchor | `#overview` | `index.md` | ok |
| `index.md` | 14 | image | `img/hero.png` | `img/hero.png` | ok |
| `index.md` | 16 | page | `guide/setup.md#prerequisites` | `guide/setup.md` | ok |
| `orphan.md` | 9 | page | `index.md` | `index.md` | ok |
| `reference/README.md` | 6 | page | `api.md` | `reference/api.md` | ok |

## Extension usage

### Admonitions

| Page | Line | Marker | Kind | Custom title | Class |
| --- | ---: | --- | --- | --- | --- |
| `guide/advanced/deep.md` | 12 | `??? ` | `tip` |  | transformed |
| `guide/advanced/deep.md` | 15 | `!!! ` | `abstract` |  | human_review |
| `guide/setup.md` | 10 | `!!! ` | `note` |  | transformed |
| `guide/setup.md` | 13 | `!!! ` | `warning` | "Custom title" | transformed |

### Tabs

| Page | Line | Label |
| --- | ---: | --- |
| `reference/api.md` | 10 | "Request" |
| `reference/api.md` | 16 | "Response" |

### Snippets

| Page | Line | Target | Resolved | Status |
| --- | ---: | --- | --- | --- |
| `reference/api.md` | 24 | `snippets/shared.md` | `snippets/shared.md` | ok |
| `reference/api.md` | 28 | `snippets/missing.md` |  | **missing target** |

Machine-readable twin: `inventory.json`.
