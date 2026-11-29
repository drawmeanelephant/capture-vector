---
id: grok-bot/mapping
title: "TB ↔ Boris mapping"
parent: grok-bot
tags: [mapping]
---

Working map (v0):



Tinderbox                     → Boris


-----------------------------   -----------------------------


Note ($Name)                  → title (+ path-derived or BorisId)


Outline parent                → parent: entity-id (Satellite)


Root / no parent              → Trunk


$Text                         → Markdown body (transformed)


Basic link (unnamed/named)    → [wiki-link] (notation only) and/or relations:[kind=]


Text link                     → wiki-link or human_review


$Tags                         → tags: [...]


$URL                          → body link or dropped+reported


Prototype                     → usually scaffolding (unsupported as page)


Agent                         → unsupported (report)


Adornment                     → unsupported (report)


Alias                         → resolve to canonical id


Map Xpos/Ypos/Width/Height    → unsupported (geometry)


User attrs outside closed set → sidecar / body appendix / drop+report


$BorisId (user)               → id: (exact when valid)


$BorisParent (user)           → parent: (exact when valid)


$BorisStatus (user)           → status:


$ExportClass                  → lab-only projection hint

[[grok-bot/constraints/closed-fm]]

<!-- boris-migration-provenance
source_tbx_id: 1789651344
-->
