# Ghost inventory

Read-only Ghost 5 export archaeology. Source export and `content/` media are never modified.

| Field | Value |
| --- | --- |
| Source | `/CAPTURE_ROOT/src/mini-ghost/ghost-export.json` |
| SHA-256 | `05c17d006fd3d53d3ac2417369cb61f3f67b7fb78810bde8a79a1129581a5f7d` |
| Ghost version | 5.105.0 |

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

## Posts and pages

| Slug | Type | Status | Visibility | Body | Tags | Internal tags | Authors |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `about` | page | published | public | html |  |  | example-author |
| `draft-notes` | post | draft | public | html |  |  | example-author |
| `lexical-dispatch` | post | published | members | lexical |  |  | example-author |
| `mobiledoc-legacy` | post | published | paid | mobiledoc |  | #internal | example-author |
| `scheduled-release` | post | scheduled | public | html |  |  | example-author |
| `welcome-post` | post | published | public | html | news |  | example-author |

## Card histogram

| Card type | Count | Known |
| --- | ---: | --- |
| `bookmark` | 1 | yes |
| `callout` | 1 | yes |
| `gallery` | 1 | yes |
| `html` | 1 | yes |
| `paywall` | 1 | yes |
| `spectrometer` | 1 | no |

## Image refs

| Path | Source | Present |
| --- | --- | --- |
| `2024/01/hero.png` | feature_image | yes |
| `2024/02/gallery-1.png` | lexical | yes |
| `2024/02/gallery-2.png` | lexical | yes |

## Author registry (provenance only)

| Name | Slug |
| --- | --- |
| Example Author | `example-author` |

Author emails, password fields, and tokens are never inventoried. Machine-readable twin: `inventory.json`.
