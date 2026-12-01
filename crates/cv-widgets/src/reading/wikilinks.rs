use cv_model::module::Link;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use std::collections::{BTreeMap, BTreeSet};

/// Turn graph-backed page links into spans Rune's Markdown can activate.
/// Use parser ranges so code, fences, and ordinary Markdown are copied as authored.
pub(super) fn inline(
    source: String,
    targets: &BTreeMap<String, Link>,
) -> (String, BTreeMap<String, Link>) {
    let mut links = BTreeMap::new();
    if targets.is_empty() {
        return (source, links);
    }

    let mut edits = Vec::new();
    let mut occupied = BTreeSet::<String>::new();
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_WIKILINKS;
    for (event, range) in Parser::new_ext(&source, options).into_offset_iter() {
        let Event::Start(Tag::Link {
            link_type,
            dest_url,
            ..
        }) = event
        else {
            continue;
        };
        let LinkType::WikiLink { has_pothole } = link_type else {
            occupied.insert(dest_url.to_string());
            continue;
        };
        // An IR edge names a page. Heading fragments are outside that evidence.
        let Some(target) = targets.get(dest_url.as_ref()) else {
            continue;
        };
        let raw = &source[range.clone()];
        let label = if has_pothole {
            let Some((_, label)) = raw.strip_suffix("]]").and_then(|s| s.split_once('|')) else {
                continue;
            };
            label
        } else {
            &target.label
        };
        if raw.contains(['\n', '\r']) || label.trim().is_empty() {
            continue;
        }
        edits.push((range, target, label));
    }
    if edits.is_empty() {
        return (source, links);
    }

    let mut markdown = String::with_capacity(source.len());
    let mut cursor = 0;
    let mut next = 0;
    for (range, target, label) in edits {
        let url = loop {
            let candidate = format!("cv-page:{next}");
            next += 1;
            if !occupied.contains(candidate.as_str()) {
                break candidate;
            }
        };
        markdown.push_str(&source[cursor..range.start]);
        markdown.push('[');
        for ch in label.chars() {
            if ch.is_ascii_punctuation() {
                markdown.push('\\');
            }
            markdown.push(ch);
        }
        markdown.push_str("](");
        markdown.push_str(&url);
        markdown.push(')');
        links.insert(url, target.clone());
        cursor = range.end;
    }
    markdown.push_str(&source[cursor..]);
    (markdown, links)
}
