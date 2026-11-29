# Ghost → Boris conversion report

Candidate Boris Markdown from a Ghost 5 export. Source export and `content/` media are never modified.

| Field | Value |
| --- | --- |
| Source | `/CAPTURE_ROOT/src/mini-ghost/ghost-export.json` |
| SHA-256 | `05c17d006fd3d53d3ac2417369cb61f3f67b7fb78810bde8a79a1129581a5f7d` |
| Pages | 6 |
| Findings | 13 |
| Assets copied | 3 |

## Construct dispositions

| Construct | Class | Count |
| --- | --- | ---: |
| post row (type: post) | `transformed` | 5 |
| page row (type: page) | `transformed` | 1 |
| status: published | `exact` | 4 |
| status: draft | `transformed` | 1 |
| status: scheduled | `transformed` | 1 |
| visibility: public | `exact` | 4 |
| visibility: members/paid/tiers | `human_review` | 2 |
| public tag via posts_tags | `transformed` | 1 |
| internal tag (#-prefixed name, visibility: internal) | `human_review` | 1 |
| html body | `transformed` | 4 |
| lexical body (JSON string) | `transformed` | 1 |
| mobiledoc body (JSON string) | `transformed` | 1 |
| lexical link node with __GHOST_URL__ | `transformed` | 1 |
| feature_image at __GHOST_URL__/content/images/... | `transformed` | 1 |
| bookmark card | `transformed` | 1 |
| gallery card | `transformed` | 1 |
| html card | `transformed` | 1 |
| callout card | `transformed` | 1 |
| paywall card | `unsupported` | 1 |
| unknown card type | `human_review` | 1 |
| users / posts_authors | `unsupported` | 7 |
| meta block (exported_on, version) | `unsupported` | 1 |
| post id / uuid / slug | `unsupported` | 6 |

## Pages

| Entity | Ghost status | Boris status | Visibility | Body | Conversion |
| --- | --- | --- | --- | --- | --- |
| `pages/about` | published | published | public | html | `transformed` |
| `posts/draft-notes` | draft | draft | public | html | `transformed` |
| `posts/lexical-dispatch` | published | draft | members | lexical | `human_review` |
| `posts/mobiledoc-legacy` | published | draft | paid | mobiledoc | `human_review` |
| `posts/scheduled-release` | scheduled | draft | public | html | `transformed` |
| `posts/welcome-post` | published | published | public | html | `human_review` |

## Findings

| Entity | Code | Class | Detail |
| --- | --- | --- | --- |
| `` | `authors_provenance_only` | `unsupported` | users / posts_authors kept as slugs in provenance_manifest.json |
| `` | `export_meta_provenance_only` | `unsupported` | Ghost 5.105.0 |
| `pages/about` | `published_at_needs_summary` | `transformed` | no custom_excerpt; Boris requires summary with published_at, date kept in provenance |
| `posts/lexical-dispatch` | `callout_kind` | `transformed` | emoji "💡" -> kind "tip" |
| `posts/lexical-dispatch` | `html_card_inline` | `transformed` | raw HTML card embedded inline |
| `posts/lexical-dispatch` | `paywall_dropped` | `unsupported` | membership marker dropped from body |
| `posts/lexical-dispatch` | `unknown_card` | `human_review` | spectrometer: {"type":"spectrometer","reading":42} |
| `posts/lexical-dispatch` | `visibility_gated` | `human_review` | visibility members: emitted as draft, never published |
| `posts/mobiledoc-legacy` | `internal_tag_excluded` | `human_review` | #internal |
| `posts/mobiledoc-legacy` | `mobiledoc_body` | `transformed` | legacy mobiledoc sections converted |
| `posts/mobiledoc-legacy` | `visibility_gated` | `human_review` | visibility paid: emitted as draft, never published |
| `posts/scheduled-release` | `status_scheduled` | `transformed` | scheduled for 2030-01-15T10:00:00.000Z; emitted as draft |
| `posts/welcome-post` | `unresolved_ghost_url` | `human_review` | __GHOST_URL__/tag/news/ |

## Assets

| Entity | Source (`content/images/`) | Output |
| --- | --- | --- |
| `posts/lexical-dispatch` | `2024/02/gallery-1.png` | `content/posts/lexical-dispatch.assets/2024/02/gallery-1.png` |
| `posts/lexical-dispatch` | `2024/02/gallery-2.png` | `content/posts/lexical-dispatch.assets/2024/02/gallery-2.png` |
| `posts/welcome-post` | `2024/01/hero.png` | `content/posts/welcome-post.assets/2024/01/hero.png` |

Author rows stay provenance only (`provenance_manifest.json`, slugs; emails are never read). Machine-readable twin: `report.json`.
