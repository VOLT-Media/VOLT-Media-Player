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

const TOO_LARGE: &str = "This request asks for too much at once.";

/// Whether `query` stays within the limits. Mistakes in it are left for the executor to report.
pub(crate) fn within_limits(query: &str) -> bool {
    if nesting(query) > MAX_NESTING {
        return false;
    }
    let Ok(document) = async_graphql::parser::parse_query(query) else {
        return true;
    };
    let mut measured = HashMap::new();
    document.operations.iter().all(|(_, operation)| {
        let size = measure(&document, &operation.node.selection_set.node, &mut measured);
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
) -> Size {
    let mut total = Size::default();
    for item in &selection.items {
        let size = match &item.node {
            Selection::Field(field) => {
                let inner = measure(document, &field.node.selection_set.node, measured);
                Size { depth: inner.depth + 1, fields: inner.fields }
            }
            Selection::InlineFragment(fragment) => {
                measure(document, &fragment.node.selection_set.node, measured)
            }
            Selection::FragmentSpread(spread) => {
                let name = spread.node.fragment_name.node.as_str();
                match (measured.get(name), document.fragments.get(name)) {
                    (Some(size), _) => *size,
                    (None, Some(fragment)) => {
                        // Counts as nothing while it is measured, so a fragment that uses
                        // itself ends here. The executor refuses those.
                        measured.insert(name, Size::default());
                        let size =
                            measure(document, &fragment.node.selection_set.node, measured);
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
        assert!(!within_limits(&nested(200_000)));
        let list = format!("{{a(b:{}{})}}", "[".repeat(200_000), "]".repeat(200_000));
        assert!(!within_limits(&list));
        // An unfinished request must not get further than a finished one.
        assert!(!within_limits(&"{a".repeat(200_000)));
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
