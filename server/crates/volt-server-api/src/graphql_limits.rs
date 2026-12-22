//! Limits on how much one GraphQL request may ask for.
//!
//! They are checked on the text and the parsed request, before anything walks its fragments:
//! a short request whose fragments repeat each other can stand for billions of fields.

use std::collections::HashMap;
use std::sync::Arc;

use async_graphql::extensions::{Extension, ExtensionContext, ExtensionFactory, NextParseQuery};
use async_graphql::parser::types::{ExecutableDocument, Selection, SelectionSet};
use async_graphql::{ServerError, ServerResult, Variables};

/// Brackets inside brackets, anywhere in the request.
const MAX_NESTING: usize = 64;
/// Fields inside fields. The deepest request of VOLT's own apps has 7, and the ones that
/// developer tools send to read the schema have about 15.
const MAX_DEPTH: usize = 20;
/// Fields in total, counting a fragment every time it is used.
const MAX_FIELDS: usize = 2_000;
/// Bytes of text, without the variables. The longest request of VOLT's own apps has about 3 KB.
/// Reading a text takes many times its size in memory.
const MAX_LENGTH: usize = 128 * 1024;

const TOO_LARGE: &str = "This request asks for too much at once.";

/// Whether `query` stays within the limits. Mistakes in it are left for the executor to report.
pub(crate) fn within_limits(query: &str) -> bool {
    if nesting(query) > MAX_NESTING || query.len() > MAX_LENGTH {
        return false;
    }
    let Ok(document) = async_graphql::parser::parse_query(query) else {
        return true;
    };
    let mut measured = HashMap::new();
    let operations = document.operations.iter().map(|(_, operation)| &operation.node.selection_set);
    // Fragments that no operation uses are walked as well when the request is checked.
    let fragments = document.fragments.values().map(|fragment| &fragment.node.selection_set);
    operations.chain(fragments).all(|selection| {
        let size = measure(&document, &selection.node, &mut measured, 0);
        size.depth <= MAX_DEPTH && size.fields <= MAX_FIELDS
    })
}

/// Refuses requests over the limits on every connection, WebSockets included.
pub(crate) struct RequestLimits;

impl ExtensionFactory for RequestLimits {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(Self)
    }
}

#[async_graphql::async_trait::async_trait]
impl Extension for RequestLimits {
    async fn parse_query(
        &self,
        ctx: &ExtensionContext<'_>,
        query: &str,
        variables: &Variables,
        next: NextParseQuery<'_>,
    ) -> ServerResult<ExecutableDocument> {
        if !within_limits(query) {
            return Err(ServerError::new(TOO_LARGE, None));
        }
        next.run(ctx, query, variables).await
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Size {
    depth: usize,
    fields: usize,
}

/// How deep and how large a selection is. Every fragment is measured once.
fn measure<'a>(
    document: &'a ExecutableDocument,
    selection: &'a SelectionSet,
    measured: &mut HashMap<&'a str, Size>,
    level: usize,
) -> Size {
    // Thousands of fragments that each use the next one have few brackets inside each other,
    // but following them all would exhaust the stack.
    if level > MAX_NESTING {
        return Size { depth: MAX_DEPTH + 1, fields: 0 };
    }
    let level = level + 1;
    let mut total = Size::default();
    for item in &selection.items {
        let size = match &item.node {
            Selection::Field(field) => {
                let inner = measure(document, &field.node.selection_set.node, measured, level);
                Size { depth: inner.depth + 1, fields: inner.fields }
            }
            Selection::InlineFragment(fragment) => {
                measure(document, &fragment.node.selection_set.node, measured, level)
            }
            Selection::FragmentSpread(spread) => {
                let name = spread.node.fragment_name.node.as_str();
                match (measured.get(name), document.fragments.get(name)) {
                    (Some(size), _) => *size,
                    (None, Some(fragment)) => {
                        // Counts as nothing while it is measured, so a fragment that uses
                        // itself ends here. The executor refuses those.
                        measured.insert(name, Size::default());
                        let selection = &fragment.node.selection_set.node;
                        let size = measure(document, selection, measured, level);
                        // A chain of fragments is as costly to follow as fields in fields.
                        let size = Size { depth: size.depth + 1, ..size };
                        measured.insert(name, size);
                        size
                    }
                    (None, None) => Size::default(),
                }
            }
        };
        total.depth = total.depth.max(size.depth);
        total.fields = total.fields.saturating_add(size.fields).saturating_add(1);
    }
    total
}

/// The deepest nesting of brackets in `query`, leaving out texts and comments.
fn nesting(query: &str) -> usize {
    let bytes = query.as_bytes();
    let (mut at, mut open, mut deepest) = (0, 0_usize, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'{' | b'[' | b'(' => {
                open += 1;
                deepest = deepest.max(open);
            }
            b'}' | b']' | b')' => open = open.saturating_sub(1),
            b'#' => {
                while at < bytes.len() && !matches!(bytes[at], b'\n' | b'\r') {
                    at += 1;
                }
                continue;
            }
            b'"' if bytes[at..].starts_with(b"\"\"\"") => {
                at += 3;
                while at < bytes.len() && !bytes[at..].starts_with(b"\"\"\"") {
                    at += if bytes[at..].starts_with(b"\\\"\"\"") { 4 } else { 1 };
                }
                at += 3;
                continue;
            }
            b'"' => {
                at += 1;
                while at < bytes.len() && !matches!(bytes[at], b'"' | b'\n' | b'\r') {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            _ => {}
        }
        at += 1;
    }
    deepest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_requests_are_refused() {
        let nested = |levels: usize| format!("{}{}", "{a".repeat(levels), "}".repeat(levels));
        assert!(within_limits(&nested(MAX_DEPTH)));
        assert!(!within_limits(&nested(MAX_DEPTH + 1)));
        // Deep enough to exhaust the stack of anything that follows it.
        assert_eq!(nesting(&nested(200_000)), 200_000);
        assert!(!within_limits(&nested(200_000)));
        assert!(!within_limits(&nested(20_000)));
        let list = |levels: usize| format!("{{a(b:{}{})}}", "[".repeat(levels), "]".repeat(levels));
        assert!(within_limits(&list(MAX_NESTING - 2)));
        assert!(!within_limits(&list(MAX_NESTING)));
        assert!(!within_limits(&list(200_000)));
        // An unfinished request must not get further than a finished one.
        assert!(!within_limits(&"{a".repeat(20_000)));
    }

    #[test]
    fn long_chains_of_fragments_are_refused() {
        let chain = |start: &str, length: usize| {
            let mut query = format!("{start} fragment f{length} on Query {{ __typename }}");
            for level in 0..length {
                query += &format!(" fragment f{level} on Query {{ ...f{} }}", level + 1);
            }
            query
        };
        assert!(within_limits(&chain("{ ...f0 }", 10)));
        // With 3,000 in a row, whoever follows them needs a lot of stack.
        assert!(chain("{ ...f0 }", 3_000).len() < MAX_LENGTH);
        assert!(!within_limits(&chain("{ ...f0 }", 3_000)));
        assert!(!within_limits(&chain("{ __typename }", 3_000)), "unused fragments count too");
    }

    #[test]
    fn fragments_that_multiply_are_refused_quickly() {
        let mut query = String::from("{ ...f0 }");
        for level in 0..15 {
            let next = level + 1;
            query += &format!(" fragment f{level} on Query {{ ...f{next} ...f{next} ...f{next} }}");
        }
        query += " fragment f15 on Query { __typename }";
        assert!(!within_limits(&query));
        // Even when they hold nothing.
        assert!(!within_limits(&query.replace("__typename", "...missing")));
    }

    #[test]
    fn many_fields_are_refused_at_any_level() {
        let fields = |count: usize| (0..count).map(|i| format!("f{i}: id ")).collect::<String>();
        assert!(within_limits(&format!("{{ viewer {{ {} }} }}", fields(500))));
        assert!(!within_limits(&format!("{{ viewer {{ {} }} }}", fields(MAX_FIELDS))));
        // Too long to be read at all.
        let started = std::time::Instant::now();
        assert!(!within_limits(&format!("{{ {} }}", fields(3_000_000))));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    /// Every GraphQL request in the source of the client that VOLT's apps share.
    fn requests_of_the_apps() -> Vec<String> {
        let mut folders =
            vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../client/core/volt-client-core/src"))];
        let mut requests = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    for text in source.split('"') {
                        let text = text.trim_start_matches(['\\', '\r', '\n', ' ']);
                        let starts = ["query ", "mutation ", "subscription "];
                        if starts.iter().any(|start| text.starts_with(start)) && text.contains('{') {
                            requests.push(text.to_string());
                        }
                    }
                }
            }
        }
        requests
    }

    #[test]
    fn requests_of_the_apps_are_well_within_the_limits() {
        let requests = requests_of_the_apps();
        assert!(requests.len() > 120, "only {} requests were found", requests.len());
        let mut whole = 0;
        for request in &requests {
            // The few that the apps put together from pieces are checked with the others in
            // `television`, which sends what the apps send.
            if async_graphql::parser::parse_query(request).is_ok() {
                whole += 1;
                assert!(request.len() * 10 < MAX_LENGTH, "too close to the limit: {request}");
            }
            assert!(within_limits(request), "{request}");
        }
        assert!(whole > 120, "only {whole} whole requests were found");
    }

    #[test]
    fn a_fragment_that_uses_itself_is_left_to_the_executor() {
        assert!(within_limits("{ ...a } fragment a on Query { ...b } fragment b on Query { ...a }"));
    }

    #[test]
    fn brackets_in_texts_and_comments_do_not_count() {
        let brackets = "[".repeat(200);
        assert!(within_limits(&format!("{{ a(b: \"{brackets}\\\"{brackets}\") }}")));
        assert!(within_limits(&format!("{{ a(b: \"\"\"{brackets} \\\"\"\" {brackets}\"\"\") }}")));
        assert!(within_limits(&format!("{{ a # {brackets}\n }}")));
        // Closing brackets in a text must not hide open ones.
        let hidden = "[\"]\"".repeat(200);
        assert_eq!(nesting(&hidden), 200);
    }
}
