//! Online book metadata (F-204): Open Library (no key) and Google Books
//! (keyless at a low shared quota, or with the user's own API key).
//!
//! * Lookup by ISBN first, then title + author.
//! * Only the ISBN, title and author are ever sent; nothing about the user.
//! * HTTP runs in Rust (the webview's CSP allows no remote hosts): rustls
//!   with the WebPKI roots, a generic `Bookshelf/<version>` User-Agent,
//!   per-host rate limiting, timeouts, a size cap and a 7-day response cache.
//! * Everything network-facing sits behind the [`Http`] trait, so tests run
//!   on recorded fixtures without touching the network.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const USER_AGENT: &str = concat!("Bookshelf/", env!("CARGO_PKG_VERSION"));
const MAX_BODY: u64 = 10 << 20;

// ------------------------------------------------------------------ types

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Query {
    pub isbn: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
}

/// One book record from a provider, in Bookshelf's field shapes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// "openlibrary" | "google"
    pub source: String,
    pub source_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub publisher: Option<String>,
    /// "YYYY", "YYYY-MM" or "YYYY-MM-DD"
    pub pubdate: Option<String>,
    pub description: Option<String>,
    /// ISO 639-1 codes
    pub languages: Vec<String>,
    /// ISBN-13
    pub isbn: Option<String>,
    pub tags: Vec<String>,
    pub page_count: Option<u32>,
    pub cover_url: Option<String>,
    /// "isbn" | "search"
    pub matched_by: String,
    /// 0..1, how well it matches the query
    pub score: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Lookup {
    pub candidates: Vec<Candidate>,
    /// (provider, message) for providers that failed (offline, quota, …)
    pub errors: Vec<(String, String)>,
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// GET over HTTPS. Implemented by [`NetHttp`] (real network) and by test mocks.
pub trait Http: Send + Sync {
    fn get(&self, url: &str) -> Result<Response>;
}

// ------------------------------------------------------------------ network

/// The real client: rustls, generic UA, per-host spacing, timeouts, size cap.
pub struct NetHttp {
    agent: ureq::Agent,
    min_interval: Duration,
    last: Mutex<HashMap<String, Instant>>,
}

impl NetHttp {
    #[allow(deprecated)] // ring provider: fine for plain HTTPS GETs
    pub fn new() -> NetHttp {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let agent = ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::Rustls).root_certs(RootCerts::WebPki).unversioned_rustls_crypto_provider(crypto).build())
            .timeout_global(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(8)))
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .https_only(true)
            .max_redirects(3)
            .build()
            .new_agent();
        NetHttp { agent, min_interval: Duration::from_millis(1100), last: Mutex::new(HashMap::new()) }
    }

    fn wait_turn(&self, host: &str) {
        loop {
            let wait = {
                let mut m = self.last.lock().unwrap();
                let now = Instant::now();
                match m.get(host) {
                    Some(t) if now.duration_since(*t) < self.min_interval => Some(self.min_interval - now.duration_since(*t)),
                    _ => {
                        m.insert(host.to_string(), now);
                        None
                    }
                }
            };
            match wait {
                Some(d) => std::thread::sleep(d),
                None => return,
            }
        }
    }
}

impl Default for NetHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl Http for NetHttp {
    fn get(&self, url: &str) -> Result<Response> {
        let host = host_of(url).context("bad url")?;
        self.wait_turn(&host);
        let mut r = self.agent.get(url).call().with_context(|| format!("GET {host}"))?;
        let status = r.status().as_u16();
        let body = r.body_mut().with_config().limit(MAX_BODY).read_to_vec().with_context(|| format!("read {host}"))?;
        Ok(Response { status, body })
    }
}

/// Response cache in front of another [`Http`]: successful responses are
/// kept for `ttl` on disk, keyed by the URL without any `key=` parameter.
pub struct Cached<H: Http> {
    pub inner: H,
    pub dir: PathBuf,
    pub ttl: Duration,
}

impl<H: Http> Cached<H> {
    pub fn new(inner: H, dir: PathBuf) -> Self {
        Cached { inner, dir, ttl: Duration::from_secs(7 * 24 * 3600) }
    }
    fn path(&self, url: &str) -> PathBuf {
        use sha2::Digest;
        let k = strip_key(url);
        let h = sha2::Sha256::digest(k.as_bytes());
        self.dir.join(h.iter().take(16).map(|b| format!("{b:02x}")).collect::<String>())
    }
}

impl<H: Http> Http for Cached<H> {
    fn get(&self, url: &str) -> Result<Response> {
        let p = self.path(url);
        if let Ok(m) = std::fs::metadata(&p) {
            let fresh = m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age < self.ttl);
            if fresh {
                if let Ok(body) = std::fs::read(&p) {
                    return Ok(Response { status: 200, body });
                }
            }
        }
        let r = self.inner.get(url)?;
        if r.status == 200 {
            let _ = std::fs::create_dir_all(&self.dir);
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, &r.body).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
        Ok(r)
    }
}

fn strip_key(url: &str) -> String {
    match url.split_once('?') {
        Some((base, q)) => {
            let q: Vec<&str> = q.split('&').filter(|kv| !kv.starts_with("key=")).collect();
            format!("{base}?{}", q.join("&"))
        }
        None => url.to_string(),
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?; // no userinfo
    Some(host.split(':').next()?.to_ascii_lowercase())
}

// ------------------------------------------------------------------ helpers

/// Percent-encode a query value.
pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Digits/X of an ISBN, as ISBN-13 if it is a valid ISBN-10 or -13.
pub fn norm_isbn(s: &str) -> Option<String> {
    let d: String = s.chars().filter(|c| c.is_ascii_digit() || *c == 'X' || *c == 'x').map(|c| c.to_ascii_uppercase()).collect();
    match d.len() {
        13 if d.chars().all(|c| c.is_ascii_digit()) => {
            let sum: u32 = d.chars().take(12).enumerate().map(|(i, c)| c.to_digit(10).unwrap() * if i % 2 == 0 { 1 } else { 3 }).sum();
            ((10 - sum % 10) % 10 == d[12..].parse::<u32>().ok()?).then_some(d)
        }
        10 => {
            let mut sum = 0;
            for (i, c) in d.chars().enumerate() {
                let v = if c == 'X' && i == 9 { 10 } else { c.to_digit(10)? };
                sum += v * (10 - i as u32);
            }
            if sum % 11 != 0 {
                return None;
            }
            let core = format!("978{}", &d[..9]);
            let s: u32 = core.chars().enumerate().map(|(i, c)| c.to_digit(10).unwrap() * if i % 2 == 0 { 1 } else { 3 }).sum();
            Some(format!("{core}{}", (10 - s % 10) % 10))
        }
        _ => None,
    }
}

/// MARC 21 / ISO 639-2 or BCP-47 → ISO 639-1.
pub fn lang639_1(code: &str) -> Option<String> {
    let c = code.trim().to_ascii_lowercase();
    let base = c.split(['-', '_']).next().unwrap_or(&c);
    if base.len() == 2 {
        return Some(base.to_string());
    }
    let m = match base {
        "eng" => "en", "chi" | "zho" => "zh", "jpn" => "ja", "kor" => "ko", "fre" | "fra" => "fr", "ger" | "deu" => "de", "spa" => "es", "ita" => "it",
        "por" => "pt", "rus" => "ru", "dut" | "nld" => "nl", "swe" => "sv", "pol" => "pl", "tur" => "tr", "ara" => "ar", "heb" => "he", "gre" | "ell" => "el",
        "cze" | "ces" => "cs", "dan" => "da", "fin" => "fi", "nor" => "no", "hun" => "hu", "ukr" => "uk", "vie" => "vi", "tha" => "th", "ind" => "id",
        "lat" => "la", "rum" | "ron" => "ro", "per" | "fas" => "fa", "hin" => "hi", "cat" => "ca",
        _ => return None,
    };
    Some(m.to_string())
}

/// "2020", "June 1, 2005", "Apr 10, 2018", "2008-01", "06 Nov 2025" → "YYYY[-MM[-DD]]".
pub fn norm_pubdate(s: &str) -> Option<String> {
    let s = s.trim();
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let toks: Vec<String> = s.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(|t| t.to_lowercase()).collect();
    let year = toks.iter().find(|t| t.len() == 4 && t.chars().all(|c| c.is_ascii_digit()))?.clone();
    if !("1000".."2200").contains(&year.as_str()) {
        return None;
    }
    // ISO "2008-01-05" / "2008-01"
    if s.starts_with(&year) {
        let rest: Vec<&String> = toks.iter().skip(1).collect();
        let m = rest.first().and_then(|t| t.parse::<u32>().ok()).filter(|m| (1..=12).contains(m));
        let d = rest.get(1).and_then(|t| t.parse::<u32>().ok()).filter(|d| (1..=31).contains(d));
        return Some(match (m, d) {
            (Some(m), Some(d)) => format!("{year}-{m:02}-{d:02}"),
            (Some(m), None) => format!("{year}-{m:02}"),
            _ => year,
        });
    }
    let month = toks.iter().find_map(|t| MONTHS.iter().position(|m| t.starts_with(m)).map(|i| i as u32 + 1));
    let day = toks.iter().find(|t| t.len() <= 2 && t.parse::<u32>().is_ok_and(|d| (1..=31).contains(&d))).and_then(|t| t.parse::<u32>().ok());
    Some(match (month, day) {
        (Some(m), Some(d)) => format!("{year}-{m:02}-{d:02}"),
        (Some(m), None) => format!("{year}-{m:02}"),
        _ => year,
    })
}

fn strip_html(s: &str) -> String {
    let mut o = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                o.push(' ');
            }
            _ if !tag => o.push(c),
            _ => {}
        }
    }
    let o = o.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    o.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn s(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|x| !x.is_empty()).map(str::to_string)
}

fn https(url: &str) -> String {
    match url.strip_prefix("http://") {
        Some(r) => format!("https://{r}"),
        None => url.to_string(),
    }
}

fn check_status(provider: &str, r: &Response) -> Result<()> {
    match r.status {
        200 => Ok(()),
        429 => bail!("{provider}: rate limited / quota exceeded (429)"),
        403 => bail!("{provider}: access denied (403) — check the API key"),
        s => bail!("{provider}: HTTP {s}"),
    }
}

// ------------------------------------------------------------------ providers

pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    fn by_isbn(&self, http: &dyn Http, isbn: &str) -> Result<Vec<Candidate>>;
    fn search(&self, http: &dyn Http, title: &str, author: Option<&str>) -> Result<Vec<Candidate>>;
}

pub struct OpenLibrary;

impl OpenLibrary {
    pub fn isbn_url(isbn: &str) -> String {
        format!("https://openlibrary.org/api/books?bibkeys=ISBN:{}&format=json&jscmd=data", enc(isbn))
    }
    pub fn search_url(title: &str, author: Option<&str>) -> String {
        let mut u = format!("https://openlibrary.org/search.json?title={}", enc(title));
        if let Some(a) = author {
            u.push_str(&format!("&author={}", enc(a)));
        }
        u.push_str("&limit=5&fields=key,title,subtitle,author_name,first_publish_year,publish_date,isbn,publisher,language,cover_i,subject,number_of_pages_median");
        u
    }

    pub fn parse_isbn(body: &[u8]) -> Result<Vec<Candidate>> {
        let v: Value = serde_json::from_slice(body).context("openlibrary: bad JSON")?;
        let mut out = Vec::new();
        for (_k, b) in v.as_object().into_iter().flatten() {
            let ids = &b["identifiers"];
            let isbn = ids["isbn_13"].get(0).and_then(s).or_else(|| ids["isbn_10"].get(0).and_then(s)).and_then(|x| norm_isbn(&x));
            out.push(Candidate {
                source: "openlibrary".into(),
                source_id: s(&b["key"]).unwrap_or_default(),
                title: s(&b["title"]).unwrap_or_default(),
                subtitle: s(&b["subtitle"]),
                authors: b["authors"].as_array().into_iter().flatten().filter_map(|a| s(&a["name"])).collect(),
                publisher: b["publishers"].get(0).and_then(|p| s(&p["name"])),
                pubdate: s(&b["publish_date"]).and_then(|d| norm_pubdate(&d)),
                description: s(&b["notes"]).or_else(|| s(&b["description"])),
                languages: vec![],
                isbn,
                tags: b["subjects"].as_array().into_iter().flatten().filter_map(|x| s(&x["name"])).filter(|t| !t.contains(':') && t.len() < 40).take(8).collect(),
                page_count: b["number_of_pages"].as_u64().map(|n| n as u32),
                cover_url: s(&b["cover"]["large"]).or_else(|| s(&b["cover"]["medium"])).map(|u| https(&u)),
                matched_by: "isbn".into(),
                score: 0.0,
            });
        }
        Ok(out)
    }

    pub fn parse_search(body: &[u8]) -> Result<Vec<Candidate>> {
        let v: Value = serde_json::from_slice(body).context("openlibrary: bad JSON")?;
        Ok(v["docs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let langs: Vec<String> = d["language"].as_array().into_iter().flatten().filter_map(|l| l.as_str().and_then(lang639_1)).collect();
                Candidate {
                    source: "openlibrary".into(),
                    source_id: s(&d["key"]).unwrap_or_default(),
                    title: s(&d["title"]).unwrap_or_default(),
                    subtitle: s(&d["subtitle"]),
                    authors: d["author_name"].as_array().into_iter().flatten().filter_map(s).collect(),
                    publisher: d["publisher"].get(0).and_then(s),
                    pubdate: d["first_publish_year"].as_u64().map(|y| y.to_string()),
                    description: None,
                    // a work lists the languages of all its editions: only trust a single one
                    languages: if langs.len() == 1 { langs } else { vec![] },
                    isbn: d["isbn"].as_array().into_iter().flatten().filter_map(s).find_map(|i| (i.len() == 13).then(|| norm_isbn(&i)).flatten()),
                    tags: d["subject"].as_array().into_iter().flatten().filter_map(s).filter(|t| !t.contains(':') && t.len() < 40).take(8).collect(),
                    page_count: d["number_of_pages_median"].as_u64().map(|n| n as u32),
                    cover_url: d["cover_i"].as_i64().map(|c| format!("https://covers.openlibrary.org/b/id/{c}-L.jpg")),
                    matched_by: "search".into(),
                    score: 0.0,
                }
            })
            .collect())
    }
}

impl Provider for OpenLibrary {
    fn name(&self) -> &'static str {
        "openlibrary"
    }
    fn by_isbn(&self, http: &dyn Http, isbn: &str) -> Result<Vec<Candidate>> {
        let r = http.get(&Self::isbn_url(isbn))?;
        check_status("openlibrary", &r)?;
        Self::parse_isbn(&r.body)
    }
    fn search(&self, http: &dyn Http, title: &str, author: Option<&str>) -> Result<Vec<Candidate>> {
        let r = http.get(&Self::search_url(title, author))?;
        check_status("openlibrary", &r)?;
        Self::parse_search(&r.body)
    }
}

pub struct GoogleBooks {
    /// The user's own API key (settings); keyless requests share a small global quota.
    pub key: Option<String>,
}

impl GoogleBooks {
    pub fn url(&self, q: &str) -> String {
        let mut u = format!("https://www.googleapis.com/books/v1/volumes?q={}&maxResults=5&printType=books", enc(q));
        if let Some(k) = self.key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            u.push_str(&format!("&key={}", enc(k)));
        }
        u
    }

    pub fn parse(body: &[u8], matched_by: &str) -> Result<Vec<Candidate>> {
        let v: Value = serde_json::from_slice(body).context("google: bad JSON")?;
        if let Some(e) = v.get("error") {
            bail!("google: {}", s(&e["message"]).unwrap_or_else(|| "error".into()));
        }
        Ok(v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|it| {
                let b = &it["volumeInfo"];
                let ids = b["industryIdentifiers"].as_array().cloned().unwrap_or_default();
                let isbn = ["ISBN_13", "ISBN_10"].iter().find_map(|t| ids.iter().find(|i| i["type"] == *t).and_then(|i| s(&i["identifier"])).and_then(|x| norm_isbn(&x)));
                let img = &b["imageLinks"];
                let cover = ["extraLarge", "large", "medium", "thumbnail", "smallThumbnail"].iter().find_map(|k| s(&img[*k])).map(|u| https(&u).replace("&edge=curl", ""));
                Candidate {
                    source: "google".into(),
                    source_id: s(&it["id"]).unwrap_or_default(),
                    title: s(&b["title"]).unwrap_or_default(),
                    subtitle: s(&b["subtitle"]),
                    authors: b["authors"].as_array().into_iter().flatten().filter_map(s).collect(),
                    publisher: s(&b["publisher"]),
                    pubdate: s(&b["publishedDate"]).and_then(|d| norm_pubdate(&d)),
                    description: s(&b["description"]).map(|d| strip_html(&d)),
                    languages: s(&b["language"]).and_then(|l| lang639_1(&l)).into_iter().collect(),
                    isbn,
                    tags: b["categories"].as_array().into_iter().flatten().filter_map(s).collect(),
                    page_count: b["pageCount"].as_u64().map(|n| n as u32),
                    cover_url: cover,
                    matched_by: matched_by.into(),
                    score: 0.0,
                }
            })
            .collect())
    }
}

impl Provider for GoogleBooks {
    fn name(&self) -> &'static str {
        "google"
    }
    fn by_isbn(&self, http: &dyn Http, isbn: &str) -> Result<Vec<Candidate>> {
        let r = http.get(&self.url(&format!("isbn:{isbn}")))?;
        check_status("google", &r)?;
        Self::parse(&r.body, "isbn")
    }
    fn search(&self, http: &dyn Http, title: &str, author: Option<&str>) -> Result<Vec<Candidate>> {
        let mut q = format!("intitle:{title}");
        if let Some(a) = author {
            q.push_str(&format!(" inauthor:{a}"));
        }
        let r = http.get(&self.url(&q))?;
        check_status("google", &r)?;
        Self::parse(&r.body, "search")
    }
}

// ------------------------------------------------------------------ lookup

fn key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn score(c: &Candidate, q: &Query) -> f64 {
    if c.matched_by == "isbn" {
        return 0.95;
    }
    let t = q.title.as_deref().map(key).unwrap_or_default();
    let ct = key(&c.title);
    let ts = if t.is_empty() || ct.is_empty() { 0.0 } else if ct == t { 1.0 } else if ct.starts_with(&t) || t.starts_with(&ct) { 0.85 } else { strsim::normalized_levenshtein(&t, &ct) };
    let tok = |s: &str| -> Vec<String> {
        let mut v: Vec<String> = s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|x| !x.is_empty()).map(str::to_string).collect();
        v.sort();
        v
    };
    let am = if q.authors.is_empty() {
        0.5
    } else if q.authors.iter().any(|a| c.authors.iter().any(|b| tok(a) == tok(b) || key(a) == key(b))) {
        1.0
    } else {
        0.0
    };
    (0.7 * ts + 0.3 * am).clamp(0.0, 0.94)
}

fn err_msg(name: &str, e: &anyhow::Error) -> String {
    let m = format!("{e:#}");
    m.strip_prefix(&format!("{name}: ")).map(str::to_string).unwrap_or(m)
}

/// ISBN first (every provider), then title + author if that found nothing.
/// Candidates are scored against the query and sorted best first.
pub fn lookup(http: &dyn Http, providers: &[&dyn Provider], q: &Query) -> Lookup {
    let mut out = Lookup::default();
    if let Some(isbn) = q.isbn.as_deref().and_then(norm_isbn) {
        for p in providers {
            match p.by_isbn(http, &isbn) {
                Ok(v) => out.candidates.extend(v),
                Err(e) => out.errors.push((p.name().into(), err_msg(p.name(), &e))),
            }
        }
    }
    if out.candidates.is_empty() {
        if let Some(t) = q.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            let a = q.authors.first().map(String::as_str).filter(|a| !a.trim().is_empty());
            for p in providers {
                match p.search(http, t, a) {
                    Ok(v) => out.candidates.extend(v),
                    Err(e) => out.errors.push((p.name().into(), err_msg(p.name(), &e))),
                }
            }
        }
    }
    for c in &mut out.candidates {
        c.score = score(c, q);
    }
    out.candidates.retain(|c| !c.title.is_empty());
    out.candidates.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    out
}

const COVER_HOSTS: &[&str] = &["covers.openlibrary.org", "books.google.com", "books.googleusercontent.com"];

/// Download a cover image from a provider's host (HTTPS only, allowlisted
/// hosts, image bytes only). Open Library's "no cover" placeholder (a 1×1
/// GIF / tiny file) is treated as no cover.
pub fn fetch_cover(http: &dyn Http, url: &str) -> Result<Vec<u8>> {
    let url = https(url);
    anyhow::ensure!(url.starts_with("https://"), "cover url must be https");
    let host = host_of(&url).context("bad cover url")?;
    anyhow::ensure!(COVER_HOSTS.contains(&host.as_str()) || host.ends_with(".googleusercontent.com"), "cover host {host} not allowed");
    let r = http.get(&url)?;
    check_status(&host, &r)?;
    let b = r.body;
    let image = b.starts_with(&[0xFF, 0xD8, 0xFF]) || b.starts_with(b"\x89PNG") || b.starts_with(b"GIF8") || (b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP");
    anyhow::ensure!(image, "not an image");
    anyhow::ensure!(b.len() > 1024, "no cover (placeholder)");
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(name: &str) -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/").to_string() + name).unwrap()
    }

    /// Serves fixtures by URL substring; records every URL requested.
    struct Mock {
        routes: Vec<(&'static str, u16, Vec<u8>)>,
        seen: Mutex<Vec<String>>,
    }
    impl Http for Mock {
        fn get(&self, url: &str) -> Result<Response> {
            self.seen.lock().unwrap().push(url.to_string());
            for (pat, st, body) in &self.routes {
                if url.contains(pat) {
                    return Ok(Response { status: *st, body: body.clone() });
                }
            }
            Ok(Response { status: 404, body: b"{}".to_vec() })
        }
    }

    #[test]
    fn helpers() {
        assert_eq!(norm_isbn("0-441-17271-7").as_deref(), Some("9780441172719"));
        assert_eq!(norm_isbn("978-0-441-17271-9").as_deref(), Some("9780441172719"));
        assert_eq!(norm_isbn("9780441172710"), None);
        assert_eq!(norm_isbn("7536692935").as_deref(), Some("9787536692930"));
        assert_eq!(lang639_1("chi").as_deref(), Some("zh"));
        assert_eq!(lang639_1("zh-CN").as_deref(), Some("zh"));
        assert_eq!(lang639_1("xxx"), None);
        assert_eq!(norm_pubdate("2020").as_deref(), Some("2020"));
        assert_eq!(norm_pubdate("June 1, 2005").as_deref(), Some("2005-06-01"));
        assert_eq!(norm_pubdate("06 Nov 2025").as_deref(), Some("2025-11-06"));
        assert_eq!(norm_pubdate("2008-01").as_deref(), Some("2008-01"));
        assert_eq!(norm_pubdate("April, 2018").as_deref(), Some("2018-04"));
        assert_eq!(norm_pubdate("n.d."), None);
        assert_eq!(enc("三体 a&b"), "%E4%B8%89%E4%BD%93+a%26b");
        assert_eq!(strip_key("https://x/v?q=a&key=SECRET&n=1"), "https://x/v?q=a&n=1");
        assert_eq!(host_of("https://user@Covers.OpenLibrary.org:443/b/id/1-L.jpg").as_deref(), Some("covers.openlibrary.org"));
        assert!(USER_AGENT.starts_with("Bookshelf/"));
    }

    #[test]
    fn openlibrary_isbn_fixture() {
        let v = OpenLibrary::parse_isbn(&fx("ol_isbn.json")).unwrap();
        assert_eq!(v.len(), 1);
        let c = &v[0];
        assert_eq!(c.title, "Dune");
        assert_eq!(c.authors, vec!["Frank Herbert"]);
        assert_eq!(c.publisher.as_deref(), Some("Ace"));
        assert_eq!(c.pubdate.as_deref(), Some("2020"));
        assert_eq!(c.isbn.as_deref(), Some("9780441172719"));
        assert_eq!(c.page_count, Some(896));
        assert!(c.cover_url.as_deref().unwrap().starts_with("https://covers.openlibrary.org/"));
        assert!(c.tags.contains(&"Science fiction".to_string()));
        assert!(c.tags.iter().all(|t| !t.contains(':')), "nyt:… subjects dropped");
    }

    #[test]
    fn openlibrary_search_fixture() {
        let v = OpenLibrary::parse_search(&fx("ol_search.json")).unwrap();
        assert!(v.len() >= 3);
        assert_eq!(v[0].authors, vec!["刘慈欣"]);
        assert!(v[0].languages.is_empty(), "multi-language work: no language claimed");
        assert_eq!(v[0].pubdate.as_deref(), Some("2008"));
        assert_eq!(v[0].cover_url.as_deref(), Some("https://covers.openlibrary.org/b/id/10526598-L.jpg"));
        assert!(v[0].isbn.as_deref().unwrap().starts_with("978"));
    }

    #[test]
    fn google_fixtures() {
        let v = GoogleBooks::parse(&fx("gb_volumes.synthetic.json"), "search").unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].title, "三体");
        assert_eq!(v[0].authors, vec!["刘慈欣"]);
        assert_eq!(v[0].isbn.as_deref(), Some("9787536692930"));
        assert_eq!(v[0].languages, vec!["zh"]);
        assert_eq!(v[0].pubdate.as_deref(), Some("2008-01"));
        assert!(!v[0].description.as_deref().unwrap().contains('<'));
        assert!(v[0].cover_url.as_deref().unwrap().starts_with("https://books.google.com/"));
        assert_eq!(v[1].cover_url, None);
        // the recorded quota error
        let e = GoogleBooks::parse(&fx("gb_429.json"), "isbn").unwrap_err();
        assert!(format!("{e}").contains("Quota exceeded"));
    }

    #[test]
    fn lookup_isbn_first_then_search_and_errors() {
        let m = Mock {
            routes: vec![
                ("openlibrary.org/api/books", 200, fx("ol_isbn.json")),
                ("openlibrary.org/search.json", 200, fx("ol_search.json")),
                ("googleapis.com", 429, fx("gb_429.json")),
            ],
            seen: Mutex::new(vec![]),
        };
        let ol = OpenLibrary;
        let gb = GoogleBooks { key: None };
        let ps: [&dyn Provider; 2] = [&ol, &gb];
        // ISBN hit: no title search
        let r = lookup(&m, &ps, &Query { isbn: Some("0441172717".into()), title: Some("Dune".into()), authors: vec!["Frank Herbert".into()] });
        assert_eq!(r.candidates[0].title, "Dune");
        assert_eq!(r.candidates[0].matched_by, "isbn");
        assert_eq!(r.errors.len(), 1);
        assert!(r.errors[0].1.contains("429"));
        assert!(m.seen.lock().unwrap().iter().all(|u| !u.contains("search.json")));
        // only ISBN/title/author leave the machine
        for u in m.seen.lock().unwrap().iter() {
            assert!(u.contains("9780441172719"), "{u}");
        }
        // no ISBN: title + author search, best match first
        m.seen.lock().unwrap().clear();
        let r = lookup(&m, &ps, &Query { isbn: None, title: Some("The Three-Body Problem".into()), authors: vec!["Cixin Liu".into()] });
        assert_eq!(r.candidates[0].title, "The Three-Body Problem");
        let seen = m.seen.lock().unwrap();
        assert!(seen.iter().any(|u| u.contains("title=The+Three-Body+Problem&author=Cixin+Liu")));
        // user key is sent to Google only, and never to the cache key
        let gk = GoogleBooks { key: Some("K123".into()) };
        assert!(gk.url("isbn:1").ends_with("&key=K123"));
    }

    #[test]
    fn cover_rules() {
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpg.resize(4096, 0);
        let m = Mock { routes: vec![("covers.openlibrary.org", 200, jpg.clone()), ("evil.example", 200, jpg.clone())], seen: Mutex::new(vec![]) };
        assert_eq!(fetch_cover(&m, "https://covers.openlibrary.org/b/id/1-L.jpg").unwrap().len(), 4096);
        assert!(fetch_cover(&m, "https://evil.example/x.jpg").is_err());
        assert!(fetch_cover(&m, "ftp://covers.openlibrary.org/x.jpg").is_err());
        let tiny = Mock { routes: vec![("covers", 200, b"GIF89a\x01\x00".to_vec())], seen: Mutex::new(vec![]) };
        assert!(fetch_cover(&tiny, "https://covers.openlibrary.org/b/id/1-L.jpg").is_err());
        // http is upgraded to https
        let _ = fetch_cover(&m, "http://covers.openlibrary.org/b/id/2-L.jpg").unwrap();
        assert!(m.seen.lock().unwrap().last().unwrap().starts_with("https://"));
    }

    #[test]
    fn cache_serves_repeats_and_ignores_key() {
        let d = tempfile::tempdir().unwrap();
        let m = Mock { routes: vec![("googleapis.com", 200, fx("gb_volumes.synthetic.json"))], seen: Mutex::new(vec![]) };
        let c = Cached::new(m, d.path().to_path_buf());
        c.get("https://www.googleapis.com/books/v1/volumes?q=a&key=ONE").unwrap();
        c.get("https://www.googleapis.com/books/v1/volumes?q=a&key=TWO").unwrap();
        assert_eq!(c.inner.seen.lock().unwrap().len(), 1);
    }
}
