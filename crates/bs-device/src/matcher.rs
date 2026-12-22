//! Map a book found on a device back to a library book.
//!
//! Order: an identifier on the device file equal to the library book's uuid
//! (Bookshelf writes the uuid into every file it sends; the scheme is ignored)
//! → ISBN → title key + author key → a unique title key when the device has
//! no usable author. Title/author keys are `bs_library::cleanup`'s, so
//! "Herbert, Frank" = "Frank Herbert" and "The Dune (Penguin)" = "Dune".

use bs_library::cleanup::{author_key, title_key};
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct LibBook {
    pub id: u32,
    pub uuid: String,
    pub title: String,
    pub authors: Vec<String>,
    pub isbn: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Matcher {
    uuid: HashMap<String, u32>,
    isbn: HashMap<String, u32>,
    title: HashMap<String, Vec<(u32, Vec<String>)>>,
}

fn isbn_key(s: &str) -> Option<String> {
    let d: String = s.chars().filter(|c| c.is_ascii_digit() || *c == 'X' || *c == 'x').collect::<String>().to_uppercase();
    match d.len() {
        13 => Some(d),
        10 => {
            // ISBN-10 → ISBN-13
            let b = format!("978{}", &d[..9]);
            let sum: u32 = b.chars().enumerate().map(|(i, c)| c.to_digit(10).unwrap_or(0) * if i % 2 == 0 { 1 } else { 3 }).sum();
            Some(format!("{b}{}", (10 - sum % 10) % 10))
        }
        _ => None,
    }
}

fn uuid_key(s: &str) -> String {
    let s = s.trim().to_lowercase();
    s.strip_prefix("urn:uuid:").unwrap_or(&s).to_string()
}

impl Matcher {
    pub fn new(books: impl IntoIterator<Item = LibBook>) -> Matcher {
        let mut m = Matcher::default();
        for b in books {
            if !b.uuid.is_empty() {
                m.uuid.insert(uuid_key(&b.uuid), b.id);
            }
            for i in &b.isbn {
                if let Some(k) = isbn_key(i) {
                    m.isbn.entry(k).or_insert(b.id);
                }
            }
            let tk = title_key(&b.title);
            if !tk.is_empty() {
                m.title.entry(tk).or_default().push((b.id, b.authors.iter().map(|a| author_key(a)).filter(|k| !k.is_empty()).collect()));
            }
        }
        m
    }

    pub fn is_empty(&self) -> bool {
        self.uuid.is_empty() && self.title.is_empty()
    }

    /// `(library book id, why)` — why is "uuid" | "isbn" | "title-author" | "title".
    pub fn find(&self, idents: &[String], isbn: &[String], title: &str, authors: &[String]) -> Option<(u32, &'static str)> {
        for i in idents {
            if let Some(&id) = self.uuid.get(&uuid_key(i)) {
                return Some((id, "uuid"));
            }
        }
        for i in isbn.iter().chain(idents) {
            if let Some(id) = isbn_key(i).and_then(|k| self.isbn.get(&k)) {
                return Some((*id, "isbn"));
            }
        }
        let cands = self.title.get(&title_key(title))?;
        let aks: Vec<String> = authors.iter().map(|a| author_key(a)).filter(|k| !k.is_empty()).collect();
        if let Some((id, _)) = cands.iter().find(|(_, la)| la.iter().any(|k| aks.contains(k))) {
            return Some((*id, "title-author"));
        }
        // no author on the device side (or none in the library): a unique title is good enough
        if cands.len() == 1 && (aks.is_empty() || cands[0].1.is_empty()) {
            return Some((cands[0].0, "title"));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Matcher {
        let b = |id, uuid: &str, t: &str, a: &str, isbn: &[&str]| LibBook { id, uuid: uuid.into(), title: t.into(), authors: vec![a.into()], isbn: isbn.iter().map(|s| s.to_string()).collect() };
        Matcher::new([
            b(1, "6f1c2a8e-1111-4000-8000-000000000001", "三体", "刘慈欣", &[]),
            b(2, "6f1c2a8e-2222-4000-8000-000000000002", "Dune", "Frank Herbert", &["978-0-441-17271-9"]),
            b(3, "6f1c2a8e-3333-4000-8000-000000000003", "Dune", "Someone Else", &[]),
            b(4, "6f1c2a8e-4444-4000-8000-000000000004", "Walden", "Henry David Thoreau", &[]),
        ])
    }

    #[test]
    fn order() {
        let m = lib();
        assert_eq!(m.find(&["urn:uuid:6F1C2A8E-1111-4000-8000-000000000001".into()], &[], "x", &[]), Some((1, "uuid")));
        assert_eq!(m.find(&[], &["0441172717".into()], "whatever", &[]), Some((2, "isbn")));
        assert_eq!(m.find(&[], &[], "Dune", &["Herbert, Frank".into()]), Some((2, "title-author")));
        assert_eq!(m.find(&[], &[], "Dune", &["Nobody".into()]), None);
        assert_eq!(m.find(&[], &[], "Dune", &[]), None, "ambiguous title");
        assert_eq!(m.find(&[], &[], "Walden: or, Life in the Woods", &[]), Some((4, "title")));
        assert_eq!(m.find(&[], &[], "三体（典藏版）", &["刘慈欣".into()]), Some((1, "title-author")));
        assert_eq!(m.find(&[], &[], "Unknown", &[]), None);
    }
}
