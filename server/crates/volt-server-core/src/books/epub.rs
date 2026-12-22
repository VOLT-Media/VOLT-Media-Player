use super::{BookContentsEntry, archive::Archive};
use anyhow::{Context, Result};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashMap;
use url::Url;

/// Who wrote a book and what it is about, from an EPUB or a `metadata.opf` beside it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BookFacts {
    pub title: Option<String>,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub series: Option<String>,
    pub series_position: Option<String>,
    pub description: Option<String>,
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Package {
    pub facts: BookFacts,
    /// The picture on the front, as a name inside the file.
    pub cover: Option<String>,
    /// The page files in reading order.
    pub spine: Vec<String>,
    contents: Option<Contents>,
}

#[derive(Debug, Clone)]
enum Contents {
    Navigation(String),
    Ncx(String),
}

fn parse(xml: &str) -> Result<Document<'_>> {
    let options = ParsingOptions { allow_dtd: true, ..Default::default() };
    // A byte order mark is not part of the document.
    Ok(Document::parse_with_options(xml.trim_start_matches('\u{feff}'), options)?)
}

fn named<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.descendants().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn text_of(node: Node<'_, '_>) -> String {
    let text: String = node.descendants().filter(Node::is_text).filter_map(|n| n.text()).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// Descriptions are often HTML inside the XML. Only the words are kept.
fn plain_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for char in html.chars() {
        match char {
            '<' => {
                in_tag = true;
                text.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(char),
            _ => {}
        }
    }
    for (entity, char) in [
        ("&nbsp;", " "), ("&quot;", "\""), ("&#39;", "'"), ("&rsquo;", "’"), ("&lsquo;", "‘"),
        ("&rdquo;", "”"), ("&ldquo;", "“"), ("&mdash;", "—"), ("&ndash;", "–"), ("&hellip;", "…"),
        ("&lt;", "<"), ("&gt;", ">"), ("&amp;", "&"),
    ] {
        text = text.replace(entity, char);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        decoded.push(hex.unwrap_or(bytes[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// The name inside the file that `href` in `base` points to, and the place in it.
fn resolve(base: &str, href: &str) -> Option<(String, Option<String>)> {
    let mut address = Url::parse("book://book/").ok()?;
    address.path_segments_mut().ok()?.clear().extend(base.split('/'));
    let target = address.join(href).ok()?;
    if target.scheme() != "book" || target.host_str() != Some("book") {
        return None;
    }
    let name = percent_decoded(target.path().trim_start_matches('/'));
    Some((name, target.fragment().map(percent_decoded)))
}

/// Reads `<metadata>` of an OPF document, as found in EPUB files and beside Calibre's books.
pub(crate) fn facts(xml: &str) -> Result<BookFacts> {
    Ok(document_facts(&parse(xml)?))
}

fn document_facts(document: &Document<'_>) -> BookFacts {
    let root = document.root_element();
    let first = |name| named(root, name).map(text_of).find(|text| !text.is_empty());
    let metas: Vec<_> = named(root, "meta").collect();
    // EPUB 3 describes a creator in a separate `refines` line; EPUB 2 uses an attribute.
    let role = |creator: Node<'_, '_>| {
        let attribute = creator.attributes().find(|a| a.name() == "role").map(|a| a.value().to_owned());
        attribute.or_else(|| {
            let target = format!("#{}", creator.attribute("id")?);
            metas
                .iter()
                .find(|m| m.attribute("refines") == Some(&target) && m.attribute("property") == Some("role"))
                .map(|m| text_of(*m))
        })
    };
    let people = |wanted: &dyn Fn(Option<&str>) -> bool| {
        let names: Vec<_> = named(root, "creator")
            .chain(named(root, "contributor"))
            .filter(|person| {
                let role = role(*person);
                let role = role.as_deref().or((person.tag_name().name() == "creator").then_some("aut"));
                wanted(role)
            })
            .map(text_of)
            .filter(|name| !name.is_empty())
            .collect();
        some(names.join(", "))
    };
    let named_meta = |name: &str| {
        metas
            .iter()
            .find(|m| m.attribute("name") == Some(name))
            .and_then(|m| m.attribute("content"))
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let property = |name: &str| {
        metas.iter().find(|m| m.attribute("property") == Some(name)).map(|m| text_of(*m)).and_then(some)
    };
    let series = named_meta("calibre:series").or_else(|| property("belongs-to-collection"));
    BookFacts {
        title: first("title"),
        author: people(&|role| role == Some("aut")).or_else(|| first("creator")),
        narrator: people(&|role| role == Some("nrt")),
        series_position: series
            .is_some()
            .then(|| named_meta("calibre:series_index").or_else(|| property("group-position")))
            .flatten()
            .map(|position| position.strip_suffix(".0").map(str::to_owned).unwrap_or(position)),
        series,
        description: first("description").map(|text| plain_text(&text)).and_then(some),
        // Calibre writes the year 0101 when it does not know the date.
        year: first("date").and_then(|date| date.get(..4)?.parse().ok()).filter(|year| *year > 1000),
    }
}

pub(crate) fn package(archive: &mut Archive) -> Result<Package> {
    let container = archive.read_text("META-INF/container.xml")?;
    let container = parse(&container)?;
    let opf_name = named(container.root_element(), "rootfile")
        .find_map(|n| n.attribute("full-path"))
        .context("the EPUB does not name its contents")?
        .to_owned();
    let opf = archive.read_text(&opf_name)?;
    let document = parse(&opf)?;
    let root = document.root_element();

    struct Item<'a> {
        name: String,
        media_type: &'a str,
        properties: &'a str,
    }
    let items: HashMap<&str, Item<'_>> = named(root, "item")
        .filter_map(|n| {
            let (name, _) = resolve(&opf_name, n.attribute("href")?)?;
            Some((
                n.attribute("id")?,
                Item {
                    name,
                    media_type: n.attribute("media-type").unwrap_or_default(),
                    properties: n.attribute("properties").unwrap_or_default(),
                },
            ))
        })
        .collect();
    let has = |item: &Item<'_>, property: &str| item.properties.split_whitespace().any(|p| p == property);
    let spine_node = named(root, "spine").next();
    let spine = spine_node
        .into_iter()
        .flat_map(|spine| named(spine, "itemref"))
        .filter(|n| n.attribute("linear") != Some("no"))
        .filter_map(|n| items.get(n.attribute("idref")?))
        .map(|item| item.name.clone())
        .collect();
    let cover = items
        .values()
        .find(|item| has(item, "cover-image"))
        .or_else(|| {
            let id = named(root, "meta")
                .find(|m| m.attribute("name") == Some("cover"))?
                .attribute("content")?;
            items.get(id)
        })
        .filter(|item| item.media_type.starts_with("image/"))
        .map(|item| item.name.clone());
    let contents = items
        .values()
        .find(|item| has(item, "nav"))
        .map(|item| Contents::Navigation(item.name.clone()))
        .or_else(|| {
            spine_node
                .and_then(|spine| items.get(spine.attribute("toc")?))
                .or_else(|| items.values().find(|i| i.media_type == "application/x-dtbncx+xml"))
                .map(|item| Contents::Ncx(item.name.clone()))
        });
    Ok(Package { facts: document_facts(&document), cover, spine, contents })
}

/// The table of contents. A book without a readable one still opens.
pub(crate) fn contents(archive: &mut Archive, package: &Package) -> Vec<BookContentsEntry> {
    let Some(contents) = &package.contents else {
        return Vec::new();
    };
    let (Contents::Navigation(name) | Contents::Ncx(name)) = contents;
    let Ok(xml) = archive.read_text(name) else {
        return Vec::new();
    };
    let Ok(document) = parse(&xml) else {
        return Vec::new();
    };
    let root = document.root_element();
    let entry = |title: String, href: &str, depth: usize| {
        let (target, fragment) = resolve(name, href)?;
        let section = package.spine.iter().position(|section| *section == target)?;
        (!title.is_empty()).then_some(BookContentsEntry { title, section, fragment, depth })
    };
    let depth = |node: Node<'_, '_>, name: &str| {
        node.ancestors().filter(|n| n.tag_name().name() == name).count().saturating_sub(1)
    };
    match contents {
        Contents::Navigation(_) => named(root, "nav")
            .find(|nav| {
                nav.attributes().any(|a| a.name() == "type" && a.value().split_whitespace().any(|t| t == "toc"))
            })
            .or_else(|| named(root, "nav").next())
            .into_iter()
            .flat_map(|nav| named(nav, "a"))
            .filter_map(|a| entry(text_of(a), a.attribute("href")?, depth(a, "ol")))
            .collect(),
        Contents::Ncx(_) => named(root, "navPoint")
            .filter_map(|point| {
                let child = |name: &str| point.children().find(|n| n.tag_name().name() == name);
                // `ancestors` includes the point itself.
                entry(text_of(child("navLabel")?), child("content")?.attribute("src")?, depth(point, "navPoint"))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_inside_a_book_resolve_to_its_own_files() {
        let target = |base, href| resolve(base, href);
        assert_eq!(target("OEBPS/content.opf", "text/One%20two.xhtml#p%2D1"),
            Some(("OEBPS/text/One two.xhtml".into(), Some("p-1".into()))));
        assert_eq!(target("OEBPS/text/nav.xhtml", "../../../../etc/passwd"), Some(("etc/passwd".into(), None)));
        assert_eq!(target("content.opf", "https://example.com/a.xhtml"), None);
    }

    #[test]
    fn reads_facts_from_both_epub_generations() -> Result<()> {
        let old = facts(r#"<package xmlns:dc="d" xmlns:opf="o"><metadata>
            <dc:title>The Quiet Harbour</dc:title>
            <dc:creator opf:role="aut">Mara Ellison</dc:creator><dc:contributor opf:role="nrt">Tom Reed</dc:contributor>
            <dc:description>&lt;p&gt;Ships &amp;amp; storms.&lt;/p&gt;</dc:description><dc:date>2019-04-01</dc:date>
            <meta name="calibre:series" content="Harbour"/><meta name="calibre:series_index" content="2.0"/>
        </metadata></package>"#)?;
        assert_eq!(old, BookFacts {
            title: Some("The Quiet Harbour".into()), author: Some("Mara Ellison".into()),
            narrator: Some("Tom Reed".into()), series: Some("Harbour".into()), series_position: Some("2".into()),
            description: Some("Ships & storms.".into()), year: Some(2019),
        });
        let new = facts(r##"<package xmlns:dc="d"><metadata><dc:title>T</dc:title>
            <dc:creator id="a">A. Writer</dc:creator><meta refines="#a" property="role">aut</meta>
            <dc:creator id="b">B. Reader</dc:creator><meta refines="#b" property="role">nrt</meta>
            <dc:date>0101-01-01</dc:date></metadata></package>"##)?;
        assert_eq!((new.author.as_deref(), new.narrator.as_deref(), new.year), (Some("A. Writer"), Some("B. Reader"), None));
        Ok(())
    }
}
