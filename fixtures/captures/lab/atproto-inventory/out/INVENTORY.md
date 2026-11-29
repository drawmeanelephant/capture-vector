# AT Protocol repo inventory

- Source: `/CAPTURE_ROOT/src/mini-atproto`
- repo.car: `/CAPTURE_ROOT/src/mini-atproto/repo.car`
- SHA-256: `f775c58f68bf96442db85581d7d41f9d253772c64cf91016202cb8f03396edbd`
- DID: `did:plc:testuser0000000000000`
- Revision: `3kt2ze0ymf7er`
- Records: 6 across 4 collections (8 CAR blocks)

## Collections

| NSID | Records |
|---|---|
| `app.bsky.actor.profile` | 1 |
| `app.bsky.feed.like` | 1 |
| `app.bsky.feed.post` | 3 |
| `site.standard.document` | 1 |

## Posts

- Total `app.bsky.feed.post`: 3
- Top level: 1
- Self-replies (own threads): 1
- Replies to other accounts: 1

### Self-threads

| Root rkey | Replies |
|---|---|
| `3kpost1` | 1 |

Emit shape: each root becomes a Trunk page and every reply a flat Satellite (Boris Satellites cannot parent Satellites).

## Embed types

| `$type` | Count |
|---|---|
| `app.bsky.embed.images` | 1 |

## Blobs

`blobs/` directory present: **yes**

| CID | MIME | File present | Used by |
|---|---|---|---|
| `bafkreihrkbmxuxok3r5o6kkglaboi6cnadhghziqmvhcvlpsevvpydn2hi` | `image/png` | yes | `app.bsky.feed.post/3kpost1` |

Machine-readable twin: `inventory.json`.
