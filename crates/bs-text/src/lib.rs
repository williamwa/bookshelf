//! Plain-text books (F-209).
//!
//! * [`decode`]: encoding detection (BOM, BOM-less UTF-16, UTF-8, then
//!   `chardetng` for GB18030/GBK, Big5, Shift_JIS, EUC-KR …) and decoding.
//! * [`chapters`]: chapter detection (Chinese `第X章` & co., English
//!   `Chapter N`, numbered sequences, fixed-size fallback).
//! * [`epub`]: the text as an in-memory EPUB for the reader.
//!
//! [`Book::open`] ties them together; full-text indexing uses
//! [`Book::section_texts`], whose section *i* is the EPUB's spine item *i*.

pub mod chapters;
pub mod decode;
pub mod epub;

use std::path::Path;

use anyhow::{Context, Result};

pub use chapters::Section;
pub use decode::Decoded;

/// Refuse to convert files larger than this.
pub const MAX_FILE: u64 = 512 << 20;

pub struct Book {
    pub text: String,
    pub encoding: &'static str,
    pub lossy: bool,
    pub lang: &'static str,
    pub sections: Vec<Section>,
    /// Chapter rule version the sections were split with ([`chapters::RULES_VERSION`] unless asked otherwise).
    pub rules: u32,
}

impl Book {
    pub fn from_bytes(b: &[u8]) -> Book {
        Book::from_bytes_with(b, chapters::RULES_VERSION)
    }

    /// Split with chapter rule version `rules` (see [`chapters::split_with`]).
    pub fn from_bytes_with(b: &[u8], rules: u32) -> Book {
        let d = decode::decode(b);
        let lang = decode::guess_lang(&d.text, d.encoding);
        let rules = chapters::effective_rules(rules);
        let sections = chapters::split_with(&d.text, rules);
        Book { text: d.text, encoding: d.encoding, lossy: d.lossy, lang, sections, rules }
    }

    pub fn open(path: &Path) -> Result<Book> {
        Book::open_with(path, chapters::RULES_VERSION)
    }

    pub fn open_with(path: &Path, rules: u32) -> Result<Book> {
        let len = std::fs::metadata(path).with_context(|| path.display().to_string())?.len();
        anyhow::ensure!(len <= MAX_FILE, "E:FILE_TOO_BIG");
        Ok(Book::from_bytes_with(&std::fs::read(path).with_context(|| path.display().to_string())?, rules))
    }

    /// Plain text per section (heading line + body), aligned with the EPUB spine.
    pub fn section_texts(&self) -> Vec<String> {
        self.sections
            .iter()
            .map(|s| {
                let mut t = String::with_capacity(s.end - s.start + s.title.len() + 1);
                if s.heading {
                    t.push_str(&s.title);
                    t.push('\n');
                }
                t.push_str(&self.text[s.body..s.end]);
                t
            })
            .collect()
    }

    pub fn to_epub(&self, title: &str, authors: &[String], id: &str) -> Result<Vec<u8>> {
        epub::build(&self.text, &self.sections, &epub::Meta { title, authors, lang: self.lang, id })
    }

    /// `书名：…` / `作者：…` / `Title: …` / `Author: …` lines near the top
    /// (common in downloaded web novels).
    pub fn header_meta(&self) -> (Option<String>, Option<String>) {
        header_meta(&self.text)
    }
}

pub fn header_meta(text: &str) -> (Option<String>, Option<String>) {
    let (mut title, mut author) = (None, None);
    for l in text.lines().take(40) {
        let l = l.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}');
        let kv = l.split_once(['：', ':']).map(|(k, v)| (k.trim(), v.trim().trim_matches(['《', '》']).trim()));
        let Some((k, v)) = kv else { continue };
        if v.is_empty() || v.chars().count() > 60 {
            continue;
        }
        match k.to_lowercase().as_str() {
            "书名" | "書名" | "title" if title.is_none() => title = Some(v.to_string()),
            "作者" | "author" | "by" if author.is_none() => author = Some(v.to_string()),
            _ => {}
        }
    }
    (title, author)
}
