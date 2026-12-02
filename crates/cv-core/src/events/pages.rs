//! Pages lane event payload: page lifecycle verbs the app performed on
//! source content. Boris judges the result; its diagnostics arrive through
//! the ordinary watch/rebuild path.

use crate::id::StableId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PagesEvent {
    Created {
        page: StableId,
        path: String,
    },
    /// The file moved; `page` is the same Boris id before and after.
    Renamed {
        page: StableId,
        from: String,
        to: String,
    },
    /// `parent: None` made the page a Trunk.
    Reparented {
        page: StableId,
        parent: Option<StableId>,
    },
    Deleted {
        page: StableId,
        path: String,
    },
    /// Capture Vector made path-derived Boris ids explicit so page nouns
    /// keep one stable identity across later renames. This writes only the
    /// id Boris was already using; it does not rewrite links or content.
    IdentitiesPinned {
        pages: Vec<StableId>,
    },
    /// A verb that wrote nothing, or stopped before its end state
    /// (`message` says which). Failure is activity too: never silent.
    Failed {
        verb: String,
        path: String,
        message: String,
    },
}

impl PagesEvent {
    /// One line for Activity.
    pub fn summary(&self) -> String {
        match self {
            Self::Created { page, path } => format!("Page created: {} ({path})", page.0),
            Self::Renamed { page, from, to } => {
                format!("Page moved: {} ({from} → {to})", page.0)
            }
            Self::Reparented {
                page,
                parent: Some(p),
            } => {
                format!("Page reparented: {} → {}", page.0, p.0)
            }
            Self::Reparented { page, parent: None } => {
                format!("Page reparented: {} → Trunk", page.0)
            }
            Self::Deleted { page, path } => format!("Page deleted: {} ({path})", page.0),
            Self::IdentitiesPinned { pages } if pages.len() == 1 => {
                format!(
                    "Page identity pinned: {} now carries explicit id frontmatter",
                    pages[0].0
                )
            }
            Self::IdentitiesPinned { pages } => format!(
                "Page identities pinned: {} implicit-id pages now carry explicit id frontmatter",
                pages.len()
            ),
            Self::Failed {
                verb,
                path,
                message,
            } => format!("Page {verb} failed: {path}: {message}"),
        }
    }
}
