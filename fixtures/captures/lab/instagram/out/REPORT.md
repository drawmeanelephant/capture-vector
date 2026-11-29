# Instagram Takeout → Boris migration report

- **format:** `boris-instagram-migration-lab`
- **schema_version:** 3
- **source_dump:** `/CAPTURE_ROOT/src/mini-instagram`

## Summary

| metric | count |
|---|---:|
| pages | 14 |
| posts | 11 |
| reels | 1 |
| stories | 1 |
| other | 1 |
| media_manifest | 14 |
| missing_media | 3 |
| human_review | 3 |
| unsupported | 0 |

## Pages

### `instagram/other/2024/01/2024-01-12-unknown-archive-record`

- output: `content/instagram/other/2024/01/2024-01-12-unknown-archive-record.md`
- human_slug: `unknown-archive-record`
- iso_timestamp: `2024-01-12T00:00:00Z`
- cover_asset: ``
- kind: `other`
- conversion: `human_review`
- source: `your_instagram_activity/content/other_content.json`
- id_strategy: `fallback_hash`
- media_count: 1
- notes:
  - no durable media id; used fallback_hash
  - non-post archive kind
  - missing media: media/other/not_in_fixture.jpg

### `instagram/posts/2024/01/2024-01-01-simple-photo-post-with-drawmeanelephant-2`

- output: `content/instagram/posts/2024/01/2024-01-01-simple-photo-post-with-drawmeanelephant-2.md`
- human_slug: `simple-photo-post-with-drawmeanelephant`
- iso_timestamp: `2024-01-01T00:00:00Z`
- cover_asset: `2024-01-01-simple-photo-post-with-drawmeanelephant-2.assets/2024-01-01-simple-photo-post-with-drawmeanelephant-2-01.jpg`
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1
- hashtags: #drawmeanelephant
- notes:
  - entity id collision; appended counter

### `instagram/posts/2024/01/2024-01-01-simple-photo-post-with-drawmeanelephant`

- output: `content/instagram/posts/2024/01/2024-01-01-simple-photo-post-with-drawmeanelephant.md`
- human_slug: `simple-photo-post-with-drawmeanelephant`
- iso_timestamp: `2024-01-01T00:00:00Z`
- cover_asset: `2024-01-01-simple-photo-post-with-drawmeanelephant.assets/2024-01-01-simple-photo-post-with-drawmeanelephant-01.jpg`
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1
- hashtags: #drawmeanelephant, #日本語

### `instagram/posts/2024/01/2024-01-02-carousel-two-frames-caf`

- output: `content/instagram/posts/2024/01/2024-01-02-carousel-two-frames-caf.md`
- human_slug: `carousel-two-frames-caf`
- iso_timestamp: `2024-01-02T00:00:00Z`
- cover_asset: `2024-01-02-carousel-two-frames-caf.assets/2024-01-02-carousel-two-frames-caf-01.jpg`
- kind: `post`
- conversion: `transformed`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 2
- notes:
  - carousel: multiple media items

### `instagram/posts/2024/01/2024-01-03-video-post-no-ocr`

- output: `content/instagram/posts/2024/01/2024-01-03-video-post-no-ocr.md`
- human_slug: `video-post-no-ocr`
- iso_timestamp: `2024-01-03T00:00:00Z`
- cover_asset: ``
- kind: `post`
- conversion: `transformed`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1
- notes:
  - video media present (no embed; path preserved)

### `instagram/posts/2024/01/2024-01-04-missing-media-on-purpose`

- output: `content/instagram/posts/2024/01/2024-01-04-missing-media-on-purpose.md`
- human_slug: `missing-media-on-purpose`
- iso_timestamp: `2024-01-04T00:00:00Z`
- cover_asset: ``
- kind: `post`
- conversion: `human_review`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1
- notes:
  - missing media: media/posts/202401/missing_does_not_exist_9999999999.jpg

### `instagram/posts/2024/01/2024-01-05-duplicate-basename-path-a`

- output: `content/instagram/posts/2024/01/2024-01-05-duplicate-basename-path-a.md`
- human_slug: `duplicate-basename-path-a`
- iso_timestamp: `2024-01-05T00:00:00Z`
- cover_asset: `2024-01-05-duplicate-basename-path-a.assets/2024-01-05-duplicate-basename-path-a-01.jpg`
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1

### `instagram/posts/2024/01/2024-01-06-duplicate-basename-path-b`

- output: `content/instagram/posts/2024/01/2024-01-06-duplicate-basename-path-b.md`
- human_slug: `duplicate-basename-path-b`
- iso_timestamp: `2024-01-06T00:00:00Z`
- cover_asset: `2024-01-06-duplicate-basename-path-b.assets/2024-01-06-duplicate-basename-path-b-01.jpg`
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1

### `instagram/posts/2024/01/2024-01-07-unicode-caption-emoji-and-caf`

- output: `content/instagram/posts/2024/01/2024-01-07-unicode-caption-emoji-and-caf.md`
- human_slug: `unicode-caption-emoji-and-caf`
- iso_timestamp: `2024-01-07T00:00:00Z`
- cover_asset: `2024-01-07-unicode-caption-emoji-and-caf.assets/2024-01-07-unicode-caption-emoji-and-caf-01.jpg`
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1

### `instagram/posts/2024/01/2024-01-08-photo-post`

- output: `content/instagram/posts/2024/01/2024-01-08-photo-post.md`
- human_slug: `photo-post`
- iso_timestamp: `2024-01-08T00:00:00Z`
- cover_asset: ``
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `fallback_hash`
- media_count: 0
- notes:
  - empty media; used fallback_hash

### `instagram/posts/2024/01/2024-01-09-photo-post`

- output: `content/instagram/posts/2024/01/2024-01-09-photo-post.md`
- human_slug: `photo-post`
- iso_timestamp: `2024-01-09T00:00:00Z`
- cover_asset: `2024-01-09-photo-post.assets/2024-01-09-photo-post-01.jpg`
- kind: `post`
- conversion: `exact`
- source: `your_instagram_activity/content/posts_1.json`
- id_strategy: `durable_export_id`
- media_count: 1

### `instagram/posts/2024/01/2024-01-10-meta-escaped-caf`

- output: `content/instagram/posts/2024/01/2024-01-10-meta-escaped-caf.md`
- human_slug: `meta-escaped-caf`
- iso_timestamp: `2024-01-10T00:00:00Z`
- cover_asset: ``
- kind: `post`
- conversion: `human_review`
- source: `your_instagram_activity/content/posts_2.json`
- id_strategy: `durable_export_id`
- media_count: 1
- notes:
  - repaired Meta Latin-1 escaped UTF-8 text
  - missing media: media/posts/202403/meta_8888888888888888888.jpg

### `instagram/reels/2024/01/2024-01-10-reel-cover-still`

- output: `content/instagram/reels/2024/01/2024-01-10-reel-cover-still.md`
- human_slug: `reel-cover-still`
- iso_timestamp: `2024-01-10T00:00:00Z`
- cover_asset: `2024-01-10-reel-cover-still.assets/2024-01-10-reel-cover-still-01.jpg`
- kind: `reel`
- conversion: `transformed`
- source: `your_instagram_activity/content/reels.json`
- id_strategy: `durable_export_id`
- media_count: 1

### `instagram/stories/2024/01/2024-01-11-story-frame`

- output: `content/instagram/stories/2024/01/2024-01-11-story-frame.md`
- human_slug: `story-frame`
- iso_timestamp: `2024-01-11T00:00:00Z`
- cover_asset: `2024-01-11-story-frame.assets/2024-01-11-story-frame-01.jpg`
- kind: `story`
- conversion: `transformed`
- source: `your_instagram_activity/content/stories.json`
- id_strategy: `durable_export_id`
- media_count: 1

## Missing media

- `instagram/posts/2024/01/2024-01-04-missing-media-on-purpose` ← `media/posts/202401/missing_does_not_exist_9999999999.jpg`
- `instagram/posts/2024/01/2024-01-10-meta-escaped-caf` ← `media/posts/202403/meta_8888888888888888888.jpg`
- `instagram/other/2024/01/2024-01-12-unknown-archive-record` ← `media/other/not_in_fixture.jpg`

---

Machine-readable twin: `report.json`.
Media enrichment manifest: `media_manifest.json`.
Generated Markdown and page-owned media under `content/`; the theme owns only layout/CSS assets.
