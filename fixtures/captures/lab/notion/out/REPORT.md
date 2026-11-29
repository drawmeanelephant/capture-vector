# Notion → Boris migration laboratory

Format: `boris-notion-migration-lab` · schema 2 · tool 0.2.0

Source export: `/CAPTURE_ROOT/src/mini-notion`

## Summary

| Metric | Count |
|---|---:|
| Pages | 9 |
| Media inventoried | 2 |
| Links resolved | 4 |
| Links unresolved | 1 |
| Links ambiguous | 1 |
| Databases (CSV) | 1 |

## Pages

- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md` → `Home` (human_review)
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.md` → `Home/Nested-Guide` (transformed)
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/Deep Page cccccccccccccccccccccccccccccccc.md` → `Home/Nested-Guide/Deep-Page` (human_review)
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Shared Name f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0.md` → `Home/Shared-Name` (transformed)
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd/Row Alpha eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee.md` → `Home/Tasks-Database/Row-Alpha` (human_review)
- `Other Root 11111111111111111111111111111111.md` → `Other-Root` (exact)
- `Other Root 11111111111111111111111111111111/Shared Name 22222222222222222222222222222222.md` → `Other-Root/Shared-Name` (transformed)
- `Properties Demo 33333333333333333333333333333333.md` → `Properties-Demo` (unsupported)
- `With Frontmatter 44444444444444444444444444444444.md` → `With-Frontmatter` (human_review)

## Links

- [resolved] `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md`: `![diagram](Home%20aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested%20Guide%20bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/diagram.png)` → `content/Home.assets/Home/Nested-Guide/diagram.png`
- [unresolved] `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md`: `[Missing](Missing%20Page%20zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz.md)`
- [resolved] `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md`: `[Nested Guide](Home%20aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested%20Guide%20bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.md)` → `Home/Nested-Guide`
- [ambiguous] `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md`: `[Shared Name](Shared%20Name.md)`
- [resolved] `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.md`: `![diagram](Nested%20Guide%20bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/diagram.png)` → `content/Home/Nested-Guide.assets/Home/Nested-Guide/diagram.png`
- [resolved] `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.md`: `[Deep Page](Nested%20Guide%20bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/Deep%20Page%20cccccccccccccccccccccccccccccccc.md)` → `Home/Nested-Guide/Deep-Page`

## Hazards

- **deep_hierarchy** in `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/Deep Page cccccccccccccccccccccccccccccccc.md`: entity depth 2; review parent attachment
- **database_csv** in `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd.csv`: Notion database CSV view is not converted to Boris pages; inventoried for human review
- **deep_hierarchy** in `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd/Row Alpha eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee.md`: entity depth 2; review parent attachment
- **embed** in `Properties Demo 33333333333333333333333333333333.md`: embed/iframe-like content retained raw (not fetched)
- **relation_or_rollup** in `Properties Demo 33333333333333333333333333333333.md`: relation/rollup property markers retained raw (not evaluated)
- **synced_block** in `Properties Demo 33333333333333333333333333333333.md`: synced block marker retained raw (not expanded)
- **unsupported_block** in `Properties Demo 33333333333333333333333333333333.md`: unsupported Notion block placeholder retained raw
- **unknown_frontmatter_key** in `With Frontmatter 44444444444444444444444444444444.md`: key `cssclass` not in Boris closed grammar

## Unsupported items

- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd.csv` (database_csv): Notion database CSV view is not converted to Boris pages; inventoried for human review

## Human review queue

- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md` — ambiguous: [Shared Name](Shared%20Name.md)
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md` — unresolved: [Missing](Missing%20Page%20zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz.md)
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/Deep Page cccccccccccccccccccccccccccccccc.md` — deep_hierarchy: Home/Nested-Guide/Deep-Page
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd.csv` — database_csv: Notion database CSV view is not converted to Boris pages; inventoried for human review
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd/Row Alpha eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee.md` — database_row_page: Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd.csv
- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Tasks Database dddddddddddddddddddddddddddddddd/Row Alpha eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee.md` — deep_hierarchy: Home/Tasks-Database/Row-Alpha
- `Properties Demo 33333333333333333333333333333333.md` — embed: embed/iframe-like content retained raw (not fetched)
- `Properties Demo 33333333333333333333333333333333.md` — relation_or_rollup: relation/rollup property markers retained raw (not evaluated)
- `Properties Demo 33333333333333333333333333333333.md` — synced_block: synced block marker retained raw (not expanded)
- `Properties Demo 33333333333333333333333333333333.md` — unsupported_block: unsupported Notion block placeholder retained raw
- `With Frontmatter 44444444444444444444444444444444.md` — unknown_frontmatter_key: cssclass

## Media

- `Home aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/Nested Guide bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/diagram.png` → `content/Home.assets/Home/Nested-Guide/diagram.png` (copied) (referenced)
- `README.md` (unreferenced; inventory only)

---

Phase-1 boundaries: official Markdown & CSV export only; no Notion API/OAuth/network; databases/CSV, relation/rollup, synced blocks, embeds, and ambiguous/unresolved links are flagged for human review — never silently discarded. Export tree never modified.
