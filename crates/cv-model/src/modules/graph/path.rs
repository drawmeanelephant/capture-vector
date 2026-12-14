//! Shortest walks over Boris page adjacency. Only the chosen walk is retained.
use super::*;
use std::collections::{HashMap, VecDeque, hash_map::Entry};

const MODES: [&str; 3] = ["Hierarchy + relations", "Relations only", "Outgoing only"];

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    All,
    Relations,
    Outgoing,
}

impl Mode {
    fn read(answer: Option<&DialogAnswer>) -> Self {
        match answer.and_then(|a| a.text("mode")) {
            Some(m) if m == MODES[Self::Relations as usize] => Self::Relations,
            Some(m) if m == MODES[Self::Outgoing as usize] => Self::Outgoing,
            _ => Self::All,
        }
    }
}

#[derive(Clone, Copy)]
enum Hop<'a> {
    Parent,
    Satellite,
    Outgoing(&'a str),
    Incoming(&'a str),
}

impl Hop<'_> {
    fn label(self) -> String {
        match self {
            Self::Parent => "parent".into(),
            Self::Satellite => "satellite".into(),
            Self::Outgoing(kind) => format!("outgoing · {kind}"),
            Self::Incoming(kind) => format!("incoming · {kind}"),
        }
    }
}

struct Query {
    from: String,
    to: String,
    mode: Mode,
}

impl Query {
    // Mark on enqueue. Frozen relation order breaks ties first, followed by
    // parent and Boris nav.children order. No hash iteration decides a path.
    fn walk(&self, index: &GraphNavIndex) -> Option<Vec<LayoutRelation>> {
        let start = index.node(&self.from)?.id;
        let end = index.node(&self.to)?.id;
        let mut queue = VecDeque::from([start]);
        let mut previous: HashMap<&str, (&str, Hop)> = HashMap::new();
        while let Some(id) = queue.pop_front() {
            if id == end {
                let mut edges = Vec::new();
                let mut at = end;
                while at != start {
                    let &(prev, hop) = previous.get(at)?;
                    edges.push(LayoutRelation {
                        from: prev.into(),
                        to: at.into(),
                        kind: hop.label(),
                    });
                    at = prev;
                }
                edges.reverse();
                return Some(edges);
            }
            let mut visit = |next, hop| {
                if next != start
                    && let Entry::Vacant(e) = previous.entry(next)
                {
                    e.insert((id, hop));
                    queue.push_back(next);
                }
            };
            let direction = if self.mode == Mode::Outgoing {
                RelationDirection::Outgoing
            } else {
                RelationDirection::Any
            };
            for r in index.relations_of(id, direction) {
                if r.from.kind != EndpointType::Page || r.to.kind != EndpointType::Page {
                    continue;
                }
                let (next, hop) = if r.from.value == id {
                    (&r.to.value, Hop::Outgoing(r.kind.as_str()))
                } else {
                    (&r.from.value, Hop::Incoming(r.kind.as_str()))
                };
                if let Some(node) = index.node(next) {
                    visit(node.id, hop);
                }
            }
            if self.mode == Mode::All {
                if let Some(parent) = index.parent_of(id) {
                    visit(parent.id, Hop::Parent);
                }
                for child in index.children_of(id) {
                    visit(child.id, Hop::Satellite);
                }
            }
        }
        None
    }
}

pub(super) struct PagePath {
    query: Query,
    pub nodes: Vec<LayoutNode>,
    pub edges: Vec<LayoutRelation>,
    pub camera: Option<Camera>,
}

impl PagePath {
    pub fn rebuild(&mut self, index: &GraphNavIndex) {
        self.camera = None;
        self.nodes.clear();
        self.edges.clear();
        let Some(edges) = self.query.walk(index) else {
            return;
        };
        let ids = std::iter::once(&self.query.from).chain(edges.iter().map(|edge| &edge.to));
        for (i, id) in ids.enumerate() {
            let node = index.node(id).expect("walk only visits indexed pages");
            self.nodes.push(LayoutNode {
                id: id.clone(),
                title: node.title.unwrap_or(id).into(),
                role: node.role.as_str().into(),
                position: [0.0, i as f32 * GRID_H],
                degree: node.degree.total,
                child_count: node.child_count,
                pinned: true,
            });
        }
        self.edges = edges;
    }

    pub fn camera(&self, viewport: [f32; 2]) -> Camera {
        self.camera.unwrap_or_else(|| {
            let extent = self.nodes.last().map_or([0.0; 2], |n| n.position);
            let fit = fit_camera(extent, viewport, false);
            Camera::new(fit.center, fit.zoom.min(1.25))
        })
    }

    pub fn status(&self) -> String {
        let hops = self.edges.len();
        let unit = if hops == 1 { "hop" } else { "hops" };
        format!("{hops} {unit} · {}", MODES[self.query.mode as usize])
    }

    pub fn row(&self, graph: &GraphModule, i: usize) -> Option<RowModel> {
        let node = self.nodes.get(i)?;
        let mut row = graph.row_for_id(None, &node.id);
        let via = if i == 0 {
            "Start"
        } else {
            &self.edges[i - 1].kind
        };
        row.detail = format!("{via} · {}", node.id);
        row.badge = Some(Chip::new((i + 1).to_string(), Tone::Normal));
        Some(row)
    }
}

impl GraphModule {
    pub(super) fn path_form(&self, answer: Option<&DialogAnswer>) -> DialogSpec {
        let field = |key| answer.and_then(|a| a.text(key));
        let from = field("from")
            .or_else(|| self.focused_id())
            .unwrap_or_default();
        DialogSpec::new(
            PATH_COMMAND,
            "Find shortest path",
            DialogKind::Form(vec![
                Field::text("to", "To", field("to").unwrap_or_default())
                    .placeholder("Page ID or title"),
                Field::text("from", "From", from),
                Field::choice("mode", "Follow", &MODES, Mode::read(answer) as usize),
            ]),
        )
        .body(
            "Enter a page ID or a unique part of a title. By default, paths follow parents, \
             satellites and page relations in either direction.",
        )
        .cancel("Cancel")
        .action("find", "Find path", ActionTone::Primary)
    }

    fn resolve_endpoint(&self, value: &str) -> Result<String, &'static str> {
        let value = value.trim();
        if value.is_empty() {
            return Err("Enter a page ID or title.");
        }
        if self.index.node(value).is_some() {
            return Ok(value.into());
        }
        let needle = value.to_lowercase();
        let mut matches = self
            .index
            .nodes()
            .filter(|n| n.title.is_some_and(|t| t.to_lowercase().contains(&needle)));
        let first = matches.next().ok_or("No matching page in this graph.")?;
        if matches.next().is_some() {
            return Err("Several pages match. Enter the exact page ID.");
        }
        Ok(first.id.into())
    }

    pub(super) fn find_path(&mut self, answer: &DialogAnswer) -> Vec<Intent> {
        let resolve = |field| self.resolve_endpoint(answer.text(field).unwrap_or_default());
        let retry = |field, error| {
            vec![Intent::dialog(
                self.path_form(Some(answer)).error_on(field, error),
            )]
        };
        let from = match resolve("from") {
            Ok(id) => id,
            Err(e) => return retry("from", e),
        };
        let to = match resolve("to") {
            Ok(id) => id,
            Err(e) => return retry("to", e),
        };
        if from == to {
            return retry("to", "Choose a different destination.");
        }
        let mut path = PagePath {
            query: Query {
                from: from.clone(),
                to,
                mode: Mode::read(Some(answer)),
            },
            nodes: Vec::new(),
            edges: Vec::new(),
            camera: None,
        };
        path.rebuild(&self.index);
        if path.nodes.is_empty() {
            return vec![Intent::dialog(self.path_form(Some(answer)).error(
                "No path found. Try a different destination or change which connections to follow.",
            ))];
        }
        self.path = Some(path);
        self.reveal(&from, PATH)
    }
}
