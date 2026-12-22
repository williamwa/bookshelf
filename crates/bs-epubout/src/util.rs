//! Small shared helpers: XML escaping, entity resolution, zip path joining, a well-formedness checker.

pub(crate) fn esc_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            // XML 1.0 forbids most C0 controls even escaped; drop them
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

pub(crate) fn esc_attr(s: &str) -> String {
    esc_text(s).replace('"', "&quot;").replace(['\n', '\r', '\t'], " ")
}

/// Resolve `&name;` (without `&`/`;`): numeric references and the XML predefined entities (+ a few HTML ones we care about).
pub(crate) fn resolve_ref(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let v = if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok()? } else { n.parse().ok()? };
        return char::from_u32(v);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "rdquo" => '\u{201d}',
        "rsquo" => '\u{2019}',
        "raquo" => '\u{bb}',
        "hellip" => '\u{2026}',
        _ => return None,
    })
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve an OPF-relative `href` against the OPF's directory inside the zip.
pub(crate) fn zip_join(base: &str, href: &str) -> String {
    let href = pct_decode(href.split('#').next().unwrap_or(""));
    let mut parts: Vec<&str> = if base.is_empty() { vec![] } else { base.split('/').collect() };
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Image type by magic bytes: (media-type, extension).
pub(crate) fn sniff_image(b: &[u8]) -> Option<(&'static str, &'static str)> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some(("image/gif", "gif"))
    } else {
        None
    }
}

/// Strict-ish XML well-formedness check (quick-xml plus our own checks): balanced and
/// matching tags, exactly one root element, no stray text outside it, unique well-formed
/// attributes, no dangling `&`, well-formed comments. Undeclared named entities (`&nbsp;`)
/// are accepted, as XHTML content documents commonly rely on the XHTML DTD for them.
pub fn xml_well_formed(xml: &str) -> Result<(), String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(xml.strip_prefix('\u{feff}').unwrap_or(xml));
    r.config_mut().check_comments = true;
    let mut depth = 0usize;
    let mut roots = 0usize;
    let check_attrs = |e: &quick_xml::events::BytesStart| -> Result<(), String> {
        for a in e.attributes().with_checks(true) {
            let a = a.map_err(|e| e.to_string())?;
            a.normalized_value(quick_xml::XmlVersion::Explicit1_0).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    loop {
        let pos = r.buffer_position();
        match r.read_event() {
            Ok(Event::Start(e)) => {
                check_attrs(&e)?;
                if depth == 0 {
                    roots += 1;
                }
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                check_attrs(&e)?;
                if depth == 0 {
                    roots += 1;
                }
            }
            Ok(Event::End(_)) => depth = depth.checked_sub(1).ok_or("unmatched end tag")?,
            Ok(Event::Text(t)) => {
                if depth == 0 && !t.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')) {
                    return Err(format!("text outside the root element at byte {pos}"));
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if depth == 0 {
                    return Err("entity outside the root element".into());
                }
                g.resolve_char_ref().map_err(|e| e.to_string())?;
            }
            Ok(Event::CData(_)) if depth == 0 => return Err("CDATA outside the root element".into()),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("{e} at byte {}", r.error_position())),
        }
    }
    if depth != 0 {
        return Err(format!("{depth} unclosed element(s) at end of document"));
    }
    if roots != 1 {
        return Err(format!("{roots} root elements"));
    }
    Ok(())
}
