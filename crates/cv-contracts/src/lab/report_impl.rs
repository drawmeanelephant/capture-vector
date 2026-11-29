use super::*;

impl Report {
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        if let Some(report) =
            decode_tool_keyed::<AtprotoReport>("report.json", format::ATPROTO, bytes)?
        {
            return Ok(Self::Atproto(report));
        }
        let (k, v): (_, serde_json::Value) = decode_keyed("report.json", REPORTS, bytes)?;
        Ok(match k.format {
            format::HUGO => Self::Hugo(serde_json::from_value(v)?),
            format::JEKYLL => Self::Jekyll(serde_json::from_value(v)?),
            format::GHOST => Self::Ghost(serde_json::from_value(v)?),
            format::MKDOCS => Self::MkDocs(serde_json::from_value(v)?),
            format::MASTODON => Self::Mastodon(serde_json::from_value(v)?),
            format::ASTRO => Self::Astro(Box::new(serde_json::from_value(v)?)),
            format::INSTAGRAM => Self::Instagram(serde_json::from_value(v)?),
            format::NOTION => Self::Notion(serde_json::from_value(v)?),
            format::TINDERBOX => Self::Tinderbox(serde_json::from_value(v)?),
            format::SUBSTACK => Self::Substack(serde_json::from_value(v)?),
            format::ENEX => Self::Enex(serde_json::from_value(v)?),
            format::OBSIDIAN => Self::Obsidian(serde_json::from_value(v)?),
            format::WORDPRESS => Self::WordPress(serde_json::from_value(v)?),
            format::ASSET_FILENAME => Self::AssetFilename(serde_json::from_value(v)?),
            other => unreachable!("REPORTS lists {other} without a mirror"),
        })
    }

    pub fn key(&self) -> ReportKey {
        let versioned = |format, schema_version| {
            ReportKey::Versioned(
                *REPORTS
                    .iter()
                    .find(|k| k.format == format && k.schema_version == schema_version)
                    .expect("decoded reports carry a mirrored key"),
            )
        };
        match self {
            Self::Hugo(r) => versioned(&r.format, r.schema_version),
            Self::Jekyll(r) => versioned(&r.format, r.schema_version),
            Self::Ghost(r) => versioned(&r.format, r.schema_version),
            Self::MkDocs(r) => versioned(&r.format, r.schema_version),
            Self::Mastodon(r) => versioned(&r.format, r.schema_version),
            Self::Astro(r) => versioned(&r.format, r.schema_version),
            Self::Atproto(_) => ReportKey::Unversioned {
                format: format::ATPROTO,
            },
            Self::Instagram(r) => versioned(&r.format, r.schema_version),
            Self::Notion(r) => versioned(&r.format, r.schema_version),
            Self::Tinderbox(r) => versioned(&r.format, r.schema_version),
            Self::Substack(r) => versioned(&r.format, r.schema_version),
            Self::Enex(r) => versioned(&r.format, r.schema_version),
            Self::Obsidian(r) => versioned(&r.format, r.schema_version),
            Self::WordPress(r) => versioned(&r.format, r.schema_version),
            Self::AssetFilename(r) => versioned(&r.format, r.schema_version),
        }
    }

    pub fn tool_version(&self) -> Option<&str> {
        match self {
            Self::Hugo(r) => Some(&r.tool_version),
            Self::Jekyll(r) => Some(&r.tool_version),
            Self::Ghost(r) => Some(&r.tool_version),
            Self::MkDocs(r) => Some(&r.tool_version),
            Self::Mastodon(_) => None,
            Self::Astro(r) => Some(&r.tool_version),
            Self::Atproto(_) => None,
            Self::Instagram(r) => Some(&r.tool_version),
            Self::Notion(r) => Some(&r.tool_version),
            Self::Tinderbox(r) => Some(&r.tool_version),
            Self::Substack(r) => Some(&r.tool_version),
            Self::Enex(r) => Some(&r.tool_version),
            Self::Obsidian(r) => Some(&r.tool_version),
            Self::WordPress(r) => Some(&r.tool_version),
            Self::AssetFilename(r) => Some(&r.tool_version),
        }
    }

    /// Every page row in report order.
    pub fn pages(&self) -> Vec<PageRow<'_>> {
        match self {
            Self::Hugo(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output),
                    source: p.source.as_deref(),
                    disposition: &p.class,
                })
                .collect(),
            Self::Jekyll(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output),
                    source: p.source_path.as_deref(),
                    disposition: &p.class,
                })
                .collect(),
            Self::Ghost(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output),
                    source: None,
                    disposition: &p.conversion,
                })
                .collect(),
            Self::MkDocs(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.id,
                    output: Some(&p.output),
                    source: p.source.as_deref(),
                    disposition: &p.class,
                })
                .collect(),
            Self::Mastodon(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.id,
                    output: Some(&p.path),
                    source: None,
                    disposition: &p.class,
                })
                .collect(),
            Self::Astro(_) | Self::Atproto(_) => Vec::new(),
            Self::Instagram(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output_path),
                    source: Some(&p.source_json_path),
                    disposition: &p.conversion,
                })
                .collect(),
            Self::Notion(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output_path),
                    source: Some(&p.source_path),
                    disposition: &p.conversion,
                })
                .collect(),
            Self::Tinderbox(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: None,
                    source: None,
                    disposition: &p.class,
                })
                .collect(),
            Self::Substack(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: p.output.as_deref(),
                    source: None,
                    disposition: &p.conversion,
                })
                .collect(),
            Self::Enex(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output),
                    source: None,
                    disposition: &p.conversion,
                })
                .collect(),
            Self::Obsidian(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.entity_id,
                    output: Some(&p.output_path),
                    source: Some(&p.source_path),
                    disposition: &p.conversion,
                })
                .collect(),
            Self::WordPress(r) => r
                .pages
                .iter()
                .map(|p| PageRow {
                    entity_id: &p.proposed_entity_id,
                    output: Some(&p.output_path),
                    source: None,
                    disposition: &p.conversion,
                })
                .collect(),
            Self::AssetFilename(_) => Vec::new(),
        }
    }
}
