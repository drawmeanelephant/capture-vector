# Mastodon archive inventory

Format `boris-mastodon-migration-lab`, schema 1. Read-only; no network.

Activities: 12 Create, 1 Announce, 0 unknown. Likes: 2. Bookmarks: 1.

| Construct | Class | Count | Landing |
|-----------|-------|------:|---------|
| Create wrapping a Note | transformed | 11 | candidate page; id from status slug, published_at from published |
| Note.content (HTML) | transformed | 12 | <p>/<br>/<a>/<span> to Markdown; other tags kept raw and flagged |
| Self-reply inReplyTo (thread) | transformed | 3 | flat Satellite parent: under the thread root |
| Self-reply deeper than one level (flattened) | transformed | 2 | Satellite of the thread root; depth recorded in report |
| Reply to another account | transformed | 1 | mention link in body; inReplyTo in provenance only |
| Public visibility | transformed | 7 | status: published candidate |
| Unlisted visibility | human_review | 2 | status: draft candidate; audience in report |
| Followers-only visibility | human_review | 2 | never emitted; counted only |
| Direct visibility | human_review | 1 | never emitted; counted only |
| Announce (boost) | unsupported | 1 | not a page; counted |
| Question (poll) | human_review | 1 | draft page with a static option list |
| attachment[] Document media | transformed | 1 | copied to <stem>.assets/; name is the image alt |
| Hashtag tag | exact | 1 | tags: entry (leading # stripped) |
| Mention tag | transformed | 3 | Markdown link to the actor in body |
| Emoji tag (custom emoji) | transformed | 1 | :shortcode: kept in body; icon copied to <stem>.assets/emoji/ |
| summary + sensitive (content warning) | transformed | 1 | summary: frontmatter key and title; body unchanged |
| updated (edited post) | transformed | 1 | published_at keeps published; updated in provenance |
| likes.json | unsupported | 2 | URI membership inventoried; never pages |
| bookmarks.json | unsupported | 1 | URI membership inventoried; never pages |
| actor.json publicKey / profile fields | unsupported | 1 | keys inventoried only; never emitted |
| Unknown activity type | human_review | 0 | not a page; counted |
| Unknown Create object type | human_review | 0 | not a page; counted |
