# Astro → Boris migration archaeology

Format `boris-astro-migration-lab` schema `1` tool `0.1.0`.

Scan root: `/CAPTURE_ROOT/src/mini-astro`

This report is **read-only archaeology**. Originals were not modified.

## Summary

| Metric | Count |
|---|---:|
| Inventory files | 21 |
| Content pages | 7 |
| Stitches | 8 |
| Complete stitches | 7 |
| Proposed entity ids | 9 |
| Explained entity kinds | 9 |
| Parent/child candidates | 3 |
| Internal links | 10 |
| Broken links | 2 |
| slug conflicts | 1 |
| Assets | 3 |
| Missing assets | 2 |
| Hazards | 15 |
| Human review | 8 |

## Inventory

| source_path | kind | bytes |
|---|---|---:|
| `README.md` | other | 1041 |
| `astro.config.mjs` | config | 100 |
| `package.json` | config | 120 |
| `public/favicon.svg` | public_asset | 109 |
| `public/images/hero.png` | public_asset | 31 |
| `src/assets/logo.svg` | src_asset | 112 |
| `src/components/Callout.astro` | component | 109 |
| `src/content/blog/post-one.md` | content_page | 116 |
| `src/content/blog/post-one.mdx` | content_page | 110 |
| `src/content/config.ts` | config | 344 |
| `src/content/docs/guides.md` | content_page | 66 |
| `src/content/docs/guides/components.mdx` | content_page | 221 |
| `src/content/docs/guides/deep.md` | content_page | 244 |
| `src/content/docs/guides/intro.md` | content_page | 245 |
| `src/content/docs/index.md` | content_page | 291 |
| `src/layouts/BaseLayout.astro` | layout | 249 |
| `src/layouts/DocsLayout.astro` | layout | 244 |
| `src/pages/about.astro` | page_route | 187 |
| `src/pages/blog/[slug].astro` | page_route | 437 |
| `src/pages/docs/[...slug].astro` | page_route | 435 |
| `src/pages/index.astro` | page_route | 248 |

## Three-file stitches

A stitch binds **content** + **page route** + **layout** for one logical page.

| slug | content | route | layout | complete | notes |
|---|---|---|---|---|---|
| `about` | `—` | `src/pages/about.astro` | `src/layouts/BaseLayout.astro` | no | standalone astro route without content collection entry |
| `guides` | `src/content/docs/guides.md` | `src/pages/docs/[...slug].astro` | `src/layouts/BaseLayout.astro` | yes | content+route+layout resolved |
| `guides/components` | `src/content/docs/guides/components.mdx` | `src/pages/docs/[...slug].astro` | `src/layouts/DocsLayout.astro` | yes | content+route+layout resolved |
| `guides/deep` | `src/content/docs/guides/deep.md` | `src/pages/docs/[...slug].astro` | `src/layouts/BaseLayout.astro` | yes | content+route+layout resolved |
| `guides/intro` | `src/content/docs/guides/intro.md` | `src/pages/docs/[...slug].astro` | `src/layouts/DocsLayout.astro` | yes | content+route+layout resolved |
| `index` | `src/content/docs/index.md` | `src/pages/docs/[...slug].astro` | `src/layouts/BaseLayout.astro` | yes | content+route+layout resolved |
| `shared-slug` | `src/content/blog/post-one.md` | `src/pages/blog/[slug].astro` | `src/layouts/BaseLayout.astro` | yes | content+route+layout resolved |
| `shared-slug` | `src/content/blog/post-one.mdx` | `src/pages/blog/[slug].astro` | `src/layouts/BaseLayout.astro` | yes | content+route+layout resolved |

## Proposed Boris entity ids

| source_path | proposed_entity_id | kind | basis |
|---|---|---|---|
| `src/content/blog/post-one.md` | `blog/post-one` | `source_record` | path_under_content_root_strip_ext |
| `src/content/blog/post-one.mdx` | `blog/post-one` | `source_record` | path_under_content_root_strip_ext |
| `src/content/docs/guides.md` | `docs/guides` | `source_record` | path_under_content_root_strip_ext |
| `src/content/docs/guides/components.mdx` | `docs/guides/components` | `source_record` | path_under_content_root_strip_ext |
| `src/content/docs/guides/deep.md` | `docs/guides/deep` | `source_record` | path_under_content_root_strip_ext |
| `src/content/docs/guides/intro.md` | `docs/guides/intro` | `source_record` | path_under_content_root_strip_ext |
| `src/content/docs/index.md` | `docs/index` | `source_record` | path_under_content_root_strip_ext |
| `src/pages/about.astro` | `about` | `custom_route` | path_under_src_pages_strip_ext |
| `src/pages/index.astro` | `index` | `custom_route` | path_under_src_pages_strip_ext |

## Parent / child candidates

| child_source_path | child_id | parent_id | decision | resolved_target | target_kind | confidence | EPARENTNOTTRUNK risk |
|---|---|---|---|---|---|---|---|
| `src/content/docs/guides/components.mdx` | `docs/guides/components` | `docs/guides` | review | `docs/guides` | directory_candidate | medium | yes |
| `src/content/docs/guides/deep.md` | `docs/guides/deep` | `docs/guides` | relation | `docs/guides` | legacy_entity_id | medium | yes |
| `src/content/docs/guides/intro.md` | `docs/guides/intro` | `docs/guides` | parent | `docs/guides` | entity_id | high | no |

## Internal links

| source_path | line | kind | target |
|---|---:|---|---|
| `src/content/docs/guides/deep.md` | 17 | markdown_link | `./ghost.md` |
| `src/content/docs/guides/intro.md` | 12 | markdown_image | `../../../assets/logo.svg` |
| `src/content/docs/guides/intro.md` | 14 | markdown_link | `./deep.md` |
| `src/content/docs/index.md` | 10 | markdown_link | `./guides/does-not-exist.md` |
| `src/content/docs/index.md` | 10 | markdown_link | `./guides/intro.md` |
| `src/content/docs/index.md` | 12 | markdown_image | `/images/hero.png` |
| `src/content/docs/index.md` | 13 | markdown_image | `/images/missing-banner.png` |
| `src/pages/index.astro` | 6 | html_href | `/docs` |
| `src/pages/index.astro` | 7 | html_src | `/images/hero.png` |
| `src/pages/index.astro` | 8 | html_src | `/images/not-there.png` |

## Broken links

| source_path | line | target | reason |
|---|---:|---|---|
| `src/content/docs/guides/deep.md` | 17 | `./ghost.md` | target_not_found |
| `src/content/docs/index.md` | 10 | `./guides/does-not-exist.md` | target_not_found |

## Slug conflicts

- **`shared-slug`** (duplicate_slug):
  - `src/content/blog/post-one.md`
  - `src/content/blog/post-one.mdx`

## Assets

| source_path | kind | bytes |
|---|---|---:|
| `public/favicon.svg` | public | 109 |
| `public/images/hero.png` | public | 31 |
| `src/assets/logo.svg` | src_assets | 112 |

## Missing asset references

| source_path | line | referenced |
|---|---:|---|
| `src/content/docs/index.md` | 13 | `/images/missing-banner.png` |
| `src/pages/index.astro` | 8 | `/images/not-there.png` |

## MDX component classifications

| source_path | tag | classification | deterministic transform |
|---|---|---|---|
| `src/content/docs/guides/components.mdx` | `Callout` | `manual_review` | no |

## Frontmatter / content hazards

| source_path | severity | code | message |
|---|---|---|---|
| `src/content/blog/post-one.md` | high | `unknown_frontmatter_key` | Unknown Boris frontmatter key: slug |
| `src/content/blog/post-one.mdx` | high | `mdx_source` | MDX source requires JSX/component strip before Boris Markdown |
| `src/content/blog/post-one.mdx` | high | `unknown_frontmatter_key` | Unknown Boris frontmatter key: slug |
| `src/content/docs/guides/components.mdx` | high | `astro_layout_key` | Astro frontmatter layout: is not a Boris author key (use theme layout rules) |
| `src/content/docs/guides/components.mdx` | high | `jsx_component` | JSX/MDX component tag detected; Boris allows only registered static components such as Aside |
| `src/content/docs/guides/components.mdx` | high | `mdx_export` | ESM export in MDX body will not compile under Boris |
| `src/content/docs/guides/components.mdx` | high | `mdx_import` | ESM import in content body will not compile under Boris |
| `src/content/docs/guides/components.mdx` | high | `mdx_source` | MDX source requires JSX/component strip before Boris Markdown |
| `src/content/docs/guides/deep.md` | medium | `draft_flag` | draft: is not Boris status; map to status: draft |
| `src/content/docs/guides/deep.md` | high | `legacy_parent_key` | parentEntry/parent_entry rejected by Boris; use parent only |
| `src/content/docs/guides/deep.md` | high | `nested_yaml` | Nested YAML mappings are unsupported in Boris closed frontmatter |
| `src/content/docs/guides/deep.md` | high | `unknown_frontmatter_key` | Unknown Boris frontmatter key: sidebar |
| `src/content/docs/guides/deep.md` | high | `yaml_sequence` | YAML sequence form (- item) unsupported; tags must be [a, b] on one line |
| `src/content/docs/guides/intro.md` | high | `astro_layout_key` | Astro frontmatter layout: is not a Boris author key (use theme layout rules) |
| `src/content/docs/index.md` | high | `unknown_frontmatter_key` | Unknown Boris frontmatter key: description |

## Human review

Pages/files that need author judgment before conversion.

### `src/content/blog/post-one.md`

- Codes: `duplicate_slug`, `unknown_frontmatter_key`
- Reason: Unknown Boris frontmatter key: slug; slug conflict on 'shared-slug'

### `src/content/blog/post-one.mdx`

- Codes: `duplicate_slug`, `mdx_source`, `unknown_frontmatter_key`
- Reason: MDX source requires JSX/component strip before Boris Markdown; Unknown Boris frontmatter key: slug; slug conflict on 'shared-slug'

### `src/content/docs/guides/components.mdx`

- Codes: `astro_layout_key`, `jsx_component`, `mdx_export`, `mdx_import`, `mdx_source`
- Reason: Astro frontmatter layout: is not a Boris author key (use theme layout rules); ESM export in MDX body will not compile under Boris; ESM import in content body will not compile under Boris; JSX/MDX component tag detected; Boris allows only registered static components such as Aside; MDX source requires JSX/component strip before Boris Markdown

### `src/content/docs/guides/deep.md`

- Codes: `broken_link`, `legacy_parent_key`, `nested_yaml`, `unknown_frontmatter_key`, `yaml_sequence`
- Reason: Nested YAML mappings are unsupported in Boris closed frontmatter; Unknown Boris frontmatter key: sidebar; YAML sequence form (- item) unsupported; tags must be [a, b] on one line; broken link ./ghost.md; parentEntry/parent_entry rejected by Boris; use parent only

### `src/content/docs/guides/intro.md`

- Codes: `astro_layout_key`
- Reason: Astro frontmatter layout: is not a Boris author key (use theme layout rules)

### `src/content/docs/index.md`

- Codes: `broken_link`, `missing_asset`, `unknown_frontmatter_key`
- Reason: Unknown Boris frontmatter key: description; broken link ./guides/does-not-exist.md; missing asset /images/missing-banner.png

### `src/pages/about.astro`

- Codes: `incomplete_stitch`
- Reason: standalone astro route without content collection entry

### `src/pages/index.astro`

- Codes: `missing_asset`
- Reason: missing asset /images/not-there.png

---

Machine-readable twin: `report.json`.
