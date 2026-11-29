# Mastodon archive → Boris report

Format `boris-mastodon-migration-lab`. 9 pages under `content/mastodon/`.

Not emitted (counted only, no body text): 2 followers-only, 1 direct, 1 boosts, 2 likes, 1 bookmarks, 0 unknown.

## Pages

| Id | Parent | Status | Visibility | Class |
|----|--------|--------|------------|-------|
| `mastodon/1001` | — | published | public | transformed |
| `mastodon/1004` | — | published | public | transformed |
| `mastodon/1005` | — | draft | public | human_review |
| `mastodon/1006` | — | draft | unlisted | human_review |
| `mastodon/1007` | — | published | public | transformed |
| `mastodon/1008` | — | published | public | transformed |
| `mastodon/1009` | mastodon/1008 | published | public | transformed |
| `mastodon/1010` | mastodon/1008 | draft | unlisted | human_review |
| `mastodon/1012` | — | published | public | transformed |

## Review

- `mastodon/1005` (human_review): poll (Question) rendered as a static option list; Boris has no poll widget
- `mastodon/1006` (human_review): unlisted audience; emitted as draft, never published silently
- `mastodon/1010` (transformed): self-reply depth 2 flattened to a Satellite of mastodon/1008 (two-level graph)
- `mastodon/1010` (human_review): unlisted audience; emitted as draft, never published silently
