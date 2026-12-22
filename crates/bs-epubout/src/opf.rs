//! OPF package document rewrite. We never re-serialize the whole document: one pass records
//! byte ranges (metadata children, manifest items, insertion points), then we splice — drop
//! the elements being replaced, insert fresh ones at the end of `<metadata>`/`<manifest>` —
//! so everything we don't own (unique identifier, dcterms:modified, refinements of other
//! elements, comments, formatting) stays byte-for-byte.
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::reader::NsReader;

use crate::util::{esc_attr, esc_text, resolve_ref, zip_join};
use crate::OutMeta;

pub(crate) const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
pub(crate) const OPF_NS: &str = "http://www.idpf.org/2007/opf";

type Attrs = Vec<(String, String)>;

/// Attribute by local name (ignores any prefix; never matches namespace declarations).
fn get<'a>(a: &'a Attrs, local: &str) -> Option<&'a str> {
    a.iter().find(|(k, _)| !k.starts_with("xmlns") && k.rsplit(':').next() == Some(local)).map(|(_, v)| v.as_str())
}

fn attrs_of(e: &BytesStart) -> anyhow::Result<Attrs> {
    let mut v = Vec::new();
    for a in e.attributes() {
        let a = a?;
        let val = a.normalized_value(quick_xml::XmlVersion::Explicit1_0).map(|v| v.into_owned()).unwrap_or_else(|_| a.value.to_string());
        v.push((a.key.as_ref().to_string(), val));
    }
    Ok(v)
}

fn ns_decls(a: &Attrs) -> Attrs {
    a.iter().filter(|(k, _)| k == "xmlns" || k.starts_with("xmlns:")).cloned().collect()
}

#[derive(Debug)]
struct Child {
    /// Start of the whitespace preceding the element (dropped together with it).
    lead: usize,
    range: Range<usize>,
    dc: bool,
    local: String,
    attrs: Attrs,
    text: String,
}

#[derive(Debug)]
pub(crate) struct Item {
    pub id: String,
    pub href: String,
    pub media_type: String,
    pub properties: String,
    qname: String,
    attrs: Attrs,
    lead: usize,
    tag: Range<usize>,
    empty: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Opf {
    pub version3: bool,
    unique_id: String,
    pkg_ns: Attrs,
    meta_ns: Attrs,
    meta_qname: String,
    meta_tag: Range<usize>,
    meta_empty: bool,
    meta_insert: usize,
    children: Vec<Child>,
    pub items: Vec<Item>,
    manifest_qname: String,
    manifest_insert: Option<usize>,
    /// idrefs in reading order
    pub spine: Vec<String>,
    ids: HashSet<String>,
}

pub(crate) fn parse(src: &str) -> anyhow::Result<Opf> {
    let mut r = NsReader::from_str(src);
    let mut o = Opf::default();
    let mut stack: Vec<String> = Vec::new();
    let mut meta_depth: Option<usize> = None;
    // OPF 1.x wraps Dublin Core in <dc-metadata>/<x-metadata>; treat their children as metadata children
    let mut wrap_depth: Option<usize> = None;
    let mut man_depth: Option<usize> = None;
    let mut spine_depth: Option<usize> = None;
    let mut cur: Option<(Child, usize)> = None;
    let mut last_ws: Option<usize> = None;
    let mut seen_meta = false;
    let mut seen_manifest = false;
    loop {
        let start = r.buffer_position() as usize;
        let (res, ev) = r.read_resolved_event()?;
        let dc = matches!(res, ResolveResult::Bound(Namespace(n)) if n == DC_NS);
        let end = r.buffer_position() as usize;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let local = e.local_name().as_ref().to_string();
                let local = if dc { local.to_ascii_lowercase() } else { local };
                let attrs = attrs_of(e)?;
                if let Some(id) = get(&attrs, "id") {
                    o.ids.insert(id.to_string());
                }
                let depth = stack.len();
                if cur.is_some() {
                    // nested markup inside a metadata child: only its text matters
                } else if depth == 0 && local == "package" {
                    o.version3 = get(&attrs, "version").unwrap_or("").trim().starts_with('3');
                    o.unique_id = get(&attrs, "unique-identifier").unwrap_or("").to_string();
                    o.pkg_ns = ns_decls(&attrs);
                } else if depth == 1 && local == "metadata" && !seen_meta {
                    seen_meta = true;
                    o.meta_qname = e.name().as_ref().to_string();
                    o.meta_tag = start..end;
                    o.meta_empty = empty;
                    o.meta_ns = ns_decls(&attrs);
                    if !empty {
                        meta_depth = Some(depth + 1);
                    }
                } else if meta_depth == Some(depth) && !empty && (local == "dc-metadata" || local == "x-metadata") && wrap_depth.is_none() {
                    wrap_depth = Some(depth + 1);
                } else if meta_depth == Some(depth) || wrap_depth == Some(depth) {
                    let child = Child { lead: last_ws.unwrap_or(start), range: start..end, dc, local: local.clone(), attrs, text: String::new() };
                    if empty {
                        o.children.push(child);
                    } else {
                        cur = Some((child, depth + 1));
                    }
                } else if depth == 1 && local == "manifest" && !seen_manifest {
                    seen_manifest = true;
                    o.manifest_qname = e.name().as_ref().to_string();
                    if !empty {
                        man_depth = Some(depth + 1);
                    }
                } else if man_depth == Some(depth) && local == "item" {
                    o.items.push(Item {
                        id: get(&attrs, "id").unwrap_or("").to_string(),
                        href: get(&attrs, "href").unwrap_or("").to_string(),
                        media_type: get(&attrs, "media-type").unwrap_or("").trim().to_ascii_lowercase(),
                        properties: get(&attrs, "properties").unwrap_or("").to_string(),
                        qname: e.name().as_ref().to_string(),
                        attrs,
                        lead: last_ws.unwrap_or(start),
                        tag: start..end,
                        empty,
                    });
                } else if depth == 1 && local == "spine" && !empty {
                    spine_depth = Some(depth + 1);
                } else if spine_depth == Some(depth) && local == "itemref" {
                    if let Some(idref) = get(&attrs, "idref") {
                        o.spine.push(idref.to_string());
                    }
                }
                if !empty {
                    if stack.len() > 512 {
                        anyhow::bail!("OPF nesting too deep");
                    }
                    stack.push(local);
                }
                last_ws = None;
            }
            Event::Text(t) => {
                if let Some((c, _)) = cur.as_mut() {
                    c.text.push_str(&t.xml10_content());
                } else if t.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')) {
                    last_ws.get_or_insert(start);
                } else {
                    last_ws = None;
                }
            }
            Event::GeneralRef(g) => {
                if let Some((c, _)) = cur.as_mut() {
                    if let Some(ch) = resolve_ref(&g) {
                        c.text.push(ch);
                    }
                }
                last_ws = None;
            }
            Event::CData(t) => {
                if let Some((c, _)) = cur.as_mut() {
                    c.text.push_str(&t.xml10_content());
                }
                last_ws = None;
            }
            Event::End(e) => {
                let local = e.local_name().as_ref().to_string();
                stack.pop();
                let depth = stack.len();
                if cur.as_ref().is_some_and(|(_, d)| *d == depth + 1) {
                    let (mut c, _) = cur.take().unwrap();
                    c.range.end = end;
                    c.text = c.text.trim().to_string();
                    o.children.push(c);
                } else if cur.is_none() && wrap_depth == Some(depth + 1) {
                    wrap_depth = None;
                } else if cur.is_none() && meta_depth == Some(depth + 1) && local == "metadata" {
                    o.meta_insert = last_ws.unwrap_or(start);
                    meta_depth = None;
                } else if cur.is_none() && man_depth == Some(depth + 1) && local == "manifest" {
                    o.manifest_insert = Some(last_ws.unwrap_or(start));
                    man_depth = None;
                } else if spine_depth == Some(depth + 1) && local == "spine" {
                    spine_depth = None;
                }
                last_ws = None;
            }
            Event::Eof => break,
            _ => last_ws = None,
        }
    }
    if !stack.is_empty() {
        anyhow::bail!("OPF: {} unclosed element(s)", stack.len());
    }
    if !seen_meta {
        anyhow::bail!("OPF has no <metadata>");
    }
    Ok(o)
}

pub(crate) struct Plan<'a> {
    pub meta: &'a OutMeta,
    /// (media-type, extension) of the new cover, if one is to be written
    pub cover: Option<(&'static str, &'static str)>,
    pub kepub: bool,
    pub opf_dir: &'a str,
    pub zip_names: &'a HashSet<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub opf: String,
    pub metadata_written: bool,
    /// Zip path that must receive the new cover bytes.
    pub cover_path: Option<String>,
    pub warnings: Vec<String>,
}

fn is_isbn_ident(scheme: Option<&str>, text: &str) -> bool {
    if scheme.is_some_and(|s| s.trim().eq_ignore_ascii_case("isbn")) {
        return true;
    }
    let t = text.trim().to_ascii_lowercase();
    if t.starts_with("urn:isbn:") || t.starts_with("isbn:") {
        return true;
    }
    scheme.is_none() && isbn_digits(&t).is_some()
}

/// Bare ISBN-10/13 digits (with X) if `s` looks like one.
fn isbn_digits(s: &str) -> Option<String> {
    let d: String = s.chars().filter(|c| !matches!(c, '-' | ' ')).collect::<String>().to_ascii_uppercase();
    let d = d.strip_prefix("URN:ISBN:").or_else(|| d.strip_prefix("ISBN:")).unwrap_or(&d).to_string();
    let ok13 = d.len() == 13 && d.bytes().all(|b| b.is_ascii_digit()) && (d.starts_with("978") || d.starts_with("979"));
    let ok10 = d.len() == 10 && d.is_ascii() && d[..9].bytes().all(|b| b.is_ascii_digit()) && (d.as_bytes()[9].is_ascii_digit() || d.as_bytes()[9] == b'X');
    (ok13 || ok10).then_some(d)
}

fn fmt_index(i: f64) -> String {
    if i.fract() == 0.0 && i.abs() < 1e15 {
        format!("{}", i as i64)
    } else {
        format!("{i}")
    }
}

fn some_text(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn fresh_id(ids: &mut HashSet<String>, base: &str) -> String {
    let mut id = base.to_string();
    let mut n = 1;
    while ids.contains(&id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    ids.insert(id.clone());
    id
}

fn start_tag(qname: &str, attrs: &Attrs, empty: bool) -> String {
    let mut s = format!("<{qname}");
    for (k, v) in attrs {
        s.push_str(&format!(" {k}=\"{}\"", esc_attr(v)));
    }
    s.push_str(if empty { "/>" } else { ">" });
    s
}

fn prefix_of(qname: &str) -> &str {
    qname.split_once(':').map_or("", |(p, _)| p)
}

pub(crate) fn rewrite(src: &str, o: &Opf, p: &Plan) -> Outcome {
    let m = p.meta;
    let v3 = o.version3;
    let mut out = Outcome::default();
    let mut ids = o.ids.clone();

    // --- namespace prefixes in scope at <metadata>
    let lookup = |key: &str| -> Option<&str> { o.meta_ns.iter().chain(o.pkg_ns.iter()).find(|(k, _)| k == key).map(|(_, v)| v.as_str()) };
    let bound_prefix = |ns: &str| -> Option<String> {
        o.meta_ns.iter().chain(o.pkg_ns.iter()).find(|(k, v)| v == ns && k.starts_with("xmlns:") && lookup(k) == Some(ns)).map(|(k, _)| k["xmlns:".len()..].to_string())
    };
    let mut decls = String::new();
    let mut declare = |want: &str, ns: &str| -> String {
        let mut pfx = want.to_string();
        let mut n = 1;
        while lookup(&format!("xmlns:{pfx}")).is_some_and(|v| v != ns) {
            n += 1;
            pfx = format!("{want}{n}");
        }
        decls.push_str(&format!(" xmlns:{pfx}=\"{ns}\""));
        pfx
    };
    let dc = match bound_prefix(DC_NS) {
        Some(px) => format!("{px}:"),
        None if lookup("xmlns") == Some(DC_NS) => String::new(),
        None => format!("{}:", declare("dc", DC_NS)),
    };
    let opf_attr = match bound_prefix(OPF_NS) {
        Some(px) => px,
        None => declare("opf", OPF_NS),
    };
    let opfe = if lookup("xmlns") == Some(OPF_NS) { String::new() } else { format!("{opf_attr}:") };

    // --- which existing metadata children to drop
    let mut refines: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    for c in &o.children {
        if let (Some(r), Some(pr)) = (get(&c.attrs, "refines"), get(&c.attrs, "property")) {
            refines.entry(r.trim().trim_start_matches('#')).or_default().push((pr.trim(), c.text.as_str()));
        }
    }
    let refined = |c: &Child, prop: &str| -> Vec<&str> {
        get(&c.attrs, "id").and_then(|id| refines.get(id)).map(|v| v.iter().filter(|(p, _)| *p == prop).map(|(_, t)| t.trim()).collect()).unwrap_or_default()
    };
    let title = m.title.trim();
    let authors: Vec<&str> = m.authors.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect();
    let tags: Vec<&str> = m.tags.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect();
    let series = some_text(&m.series);
    let isbn = some_text(&m.isbn);
    let uuid = some_text(&m.uuid);
    let mut drop = vec![false; o.children.len()];
    for (i, c) in o.children.iter().enumerate() {
        let name = get(&c.attrs, "name").unwrap_or("");
        drop[i] = match (c.dc, c.local.as_str()) {
            (true, "title") => !title.is_empty(),
            (true, "creator") => {
                let mut roles: Vec<&str> = get(&c.attrs, "role").map(str::trim).into_iter().collect();
                roles.extend(refined(c, "role"));
                !authors.is_empty() && (roles.is_empty() || roles.contains(&"aut"))
            }
            (true, "language") => some_text(&m.language).is_some(),
            (true, "publisher") => m.replace || some_text(&m.publisher).is_some(),
            (true, "description") => m.replace || some_text(&m.description).is_some(),
            (true, "subject") => m.replace || !tags.is_empty(),
            (true, "identifier") => {
                let scheme = get(&c.attrs, "scheme");
                let unique = !o.unique_id.is_empty() && get(&c.attrs, "id") == Some(o.unique_id.as_str());
                !unique && ((isbn.is_some() && is_isbn_ident(scheme, &c.text)) || (uuid.is_some() && scheme.is_some_and(|s| s.eq_ignore_ascii_case("bookshelf"))))
            }
            (false, "meta") => {
                ((m.replace || series.is_some()) && (name == "calibre:series" || name == "calibre:series_index"))
                    || (!title.is_empty() && name == "calibre:title_sort")
                    || (!authors.is_empty() && name == "calibre:author_link_map")
                    || ((m.replace || series.is_some()) && get(&c.attrs, "property") == Some("belongs-to-collection") && refined(c, "collection-type").first().is_none_or(|t| *t == "series"))
            }
            _ => false,
        };
    }
    // refinements of dropped elements go with them
    let dropped_ids: HashSet<&str> = o.children.iter().zip(&drop).filter(|(_, d)| **d).filter_map(|(c, _)| get(&c.attrs, "id")).collect();
    for (i, c) in o.children.iter().enumerate() {
        if get(&c.attrs, "refines").is_some_and(|r| dropped_ids.contains(r.trim().trim_start_matches('#'))) {
            drop[i] = true;
        }
    }

    // --- new metadata elements
    let mut add: Vec<String> = Vec::new();
    if !title.is_empty() {
        add.push(format!("<{dc}title>{}</{dc}title>", esc_text(title)));
    }
    for a in &authors {
        if v3 {
            let id = fresh_id(&mut ids, "bs-creator");
            add.push(format!("<{dc}creator id=\"{id}\">{}</{dc}creator>", esc_text(a)));
            add.push(format!("<{opfe}meta refines=\"#{id}\" property=\"role\" scheme=\"marc:relators\">aut</{opfe}meta>"));
        } else {
            add.push(format!("<{dc}creator {opf_attr}:role=\"aut\">{}</{dc}creator>", esc_text(a)));
        }
    }
    if let Some(l) = some_text(&m.language) {
        add.push(format!("<{dc}language>{}</{dc}language>", esc_text(l)));
    }
    if let Some(s) = some_text(&m.publisher) {
        add.push(format!("<{dc}publisher>{}</{dc}publisher>", esc_text(s)));
    }
    if let Some(s) = some_text(&m.description) {
        add.push(format!("<{dc}description>{}</{dc}description>", esc_text(s)));
    }
    for t in &tags {
        add.push(format!("<{dc}subject>{}</{dc}subject>", esc_text(t)));
    }
    if let Some(i) = isbn {
        let digits = isbn_digits(i);
        let dup = o.children.iter().any(|c| c.dc && c.local == "identifier" && get(&c.attrs, "id") == Some(o.unique_id.as_str()) && digits.is_some() && isbn_digits(&c.text) == digits);
        if !dup {
            let bare = digits.clone().unwrap_or_else(|| i.to_string());
            if v3 {
                add.push(format!("<{dc}identifier>urn:isbn:{}</{dc}identifier>", esc_text(&bare)));
            } else {
                add.push(format!("<{dc}identifier {opf_attr}:scheme=\"ISBN\">{}</{dc}identifier>", esc_text(&bare)));
            }
        }
    }
    if let Some(u) = uuid {
        add.push(format!("<{dc}identifier {opf_attr}:scheme=\"bookshelf\">{}</{dc}identifier>", esc_text(u)));
    }
    if let Some(s) = series {
        add.push(format!("<{opfe}meta name=\"calibre:series\" content=\"{}\"/>", esc_attr(s)));
        if let Some(i) = m.series_index.filter(|i| i.is_finite()) {
            add.push(format!("<{opfe}meta name=\"calibre:series_index\" content=\"{}\"/>", fmt_index(i)));
        }
        if v3 {
            let id = fresh_id(&mut ids, "bs-series");
            add.push(format!("<{opfe}meta property=\"belongs-to-collection\" id=\"{id}\">{}</{opfe}meta>", esc_text(s)));
            add.push(format!("<{opfe}meta refines=\"#{id}\" property=\"collection-type\">series</{opfe}meta>"));
            if let Some(i) = m.series_index.filter(|i| i.is_finite()) {
                add.push(format!("<{opfe}meta refines=\"#{id}\" property=\"group-position\">{}</{opfe}meta>", fmt_index(i)));
            }
        }
    }
    out.metadata_written = !add.is_empty() || drop.iter().any(|d| *d);

    // --- cover
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let is_img = |it: &Item| it.media_type.starts_with("image/") || [".jpg", ".jpeg", ".png", ".gif", ".webp"].iter().any(|x| it.href.to_ascii_lowercase().ends_with(x));
    let meta_cover = o.children.iter().position(|c| !c.dc && c.local == "meta" && get(&c.attrs, "name") == Some("cover"));
    let meta_cover_id = meta_cover.and_then(|i| get(&o.children[i].attrs, "content")).map(str::trim);
    let cover_idx = o
        .items
        .iter()
        .position(|it| it.properties.split_whitespace().any(|p| p == "cover-image"))
        .or_else(|| meta_cover_id.and_then(|id| o.items.iter().position(|it| it.id == id && is_img(it))));
    let item_edit = |it: &Item, media_type: Option<&str>, add_prop: bool, edits: &mut Vec<(Range<usize>, String)>| {
        let mut attrs = it.attrs.clone();
        if let Some(mt) = media_type {
            for (k, v) in attrs.iter_mut() {
                if k.rsplit(':').next() == Some("media-type") {
                    *v = mt.to_string();
                }
            }
        }
        if add_prop {
            match attrs.iter_mut().find(|(k, _)| k == "properties") {
                Some((_, v)) => *v = format!("{} cover-image", v.trim()).trim().to_string(),
                None => attrs.push(("properties".into(), "cover-image".into())),
            }
        }
        edits.push((it.tag.clone(), start_tag(&it.qname, &attrs, it.empty)));
    };
    let mut new_items: Vec<String> = Vec::new();
    let want_prop = v3 || p.kepub;
    let mut cover_meta_for: Option<String> = None;
    if let Some((mt, ext)) = p.cover {
        match cover_idx {
            Some(ci) => {
                let it = &o.items[ci];
                let has_prop = it.properties.split_whitespace().any(|x| x == "cover-image");
                let mt_change = (it.media_type != mt).then_some(mt);
                if mt_change.is_some() || (want_prop && !has_prop) {
                    item_edit(it, mt_change, want_prop && !has_prop, &mut edits);
                }
                out.cover_path = Some(zip_join(p.opf_dir, &it.href));
                if meta_cover_id != Some(it.id.as_str()) {
                    cover_meta_for = Some(it.id.clone());
                }
            }
            None if o.manifest_insert.is_some() => {
                let id = fresh_id(&mut ids, "bs-cover");
                let mut href = format!("bs-cover.{ext}");
                let mut n = 1;
                while p.zip_names.contains(&zip_join(p.opf_dir, &href)) {
                    n += 1;
                    href = format!("bs-cover-{n}.{ext}");
                }
                let px = o.items.first().map(|it| prefix_of(&it.qname)).unwrap_or_else(|| prefix_of(&o.manifest_qname));
                let px = if px.is_empty() { String::new() } else { format!("{px}:") };
                let props = if want_prop { " properties=\"cover-image\"" } else { "" };
                new_items.push(format!("<{px}item id=\"{id}\" href=\"{href}\" media-type=\"{mt}\"{props}/>"));
                out.cover_path = Some(zip_join(p.opf_dir, &href));
                cover_meta_for = Some(id);
            }
            None => out.warnings.push("cover: OPF has no <manifest> to add the cover to; cover not written".into()),
        }
    } else if p.kepub {
        // Kobo finds the cover through the EPUB3 property; add it for EPUB2 books too
        if let Some(ci) = cover_idx {
            let it = &o.items[ci];
            if !it.properties.split_whitespace().any(|x| x == "cover-image") {
                item_edit(it, None, true, &mut edits);
            }
        }
    }
    if let Some(id) = cover_meta_for {
        if let Some(i) = meta_cover {
            drop[i] = true;
        }
        add.push(format!("<{opfe}meta name=\"cover\" content=\"{}\"/>", esc_attr(&id)));
    }

    // --- splice
    let indent = |lead: usize, start: usize, dflt: &str| -> String {
        let ws = &src[lead..start];
        match ws.rfind('\n') {
            Some(i) => ws[i..].to_string(),
            None if !ws.is_empty() => ws.to_string(),
            None => dflt.to_string(),
        }
    };
    for (i, c) in o.children.iter().enumerate() {
        if drop[i] {
            edits.push((c.lead..c.range.end, String::new()));
        }
    }
    if !add.is_empty() {
        let ind = o.children.first().map(|c| indent(c.lead, c.range.start, "\n    ")).unwrap_or_else(|| "\n    ".into());
        let block: String = add.iter().map(|l| format!("{ind}{l}")).collect();
        let decls_used = |px: &str| decls.contains(&format!("xmlns:{px}=")) && block.contains(&format!("{px}:"));
        let used_decls: String = decls.split(" xmlns:").filter(|d| !d.is_empty()).filter(|d| decls_used(d.split('=').next().unwrap_or(""))).map(|d| format!(" xmlns:{d}")).collect();
        let t = &o.meta_tag;
        if o.meta_empty {
            edits.push((t.end - 2..t.end, format!("{used_decls}>{block}\n</{}>", o.meta_qname)));
        } else {
            if !used_decls.is_empty() {
                edits.push((t.end - 1..t.end - 1, used_decls));
            }
            edits.push((o.meta_insert..o.meta_insert, block));
        }
    }
    if let (false, Some(at)) = (new_items.is_empty(), o.manifest_insert) {
        let ind = o.items.first().map(|it| indent(it.lead, it.tag.start, "\n    ")).unwrap_or_else(|| "\n    ".into());
        edits.push((at..at, new_items.iter().map(|l| format!("{ind}{l}")).collect()));
    }
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut s = String::with_capacity(src.len() + 1024);
    let mut pos = 0;
    for (r, rep) in edits {
        if r.start < pos {
            continue; // overlapping edit (should not happen)
        }
        s.push_str(&src[pos..r.start]);
        s.push_str(&rep);
        pos = r.end;
    }
    s.push_str(&src[pos..]);
    out.opf = s;
    out
}
