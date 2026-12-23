//! Send to Kindle by e-mail (F-302).
//!
//! Amazon converts what arrives at a `…@kindle.com` address and delivers it
//! to the reader — but only from senders on the account's "Approved Personal
//! Document E-mail List". We send through the user's own SMTP account (their
//! mail provider), never through a relay of ours.
//!
//! Limits (Amazon, 2024): 50 MB per document; EPUB, PDF, DOC/DOCX, TXT, RTF,
//! HTM/HTML and images (JPEG, GIF, PNG, BMP). MOBI/AZW are no longer
//! accepted — the caller should offer a conversion instead.

use anyhow::{bail, Context, Result};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{Message, SmtpTransport, Transport};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// Amazon's per-document limit for Send to Kindle by e-mail.
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;

/// Kindle formats in order of preference when a book has several.
pub const PREFERRED: &[&str] = &["EPUB", "PDF", "DOCX", "DOC", "RTF", "TXT", "HTML", "HTM", "PNG", "JPG", "JPEG", "GIF", "BMP"];

/// MIME type for a format Amazon accepts by e-mail (format = Calibre-style upper-case extension).
pub fn mime_for(fmt: &str) -> Option<&'static str> {
    Some(match fmt.to_ascii_uppercase().as_str() {
        "EPUB" => "application/epub+zip",
        "PDF" => "application/pdf",
        "DOC" => "application/msword",
        "DOCX" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "TXT" => "text/plain; charset=utf-8",
        "RTF" => "application/rtf",
        "HTM" | "HTML" => "text/html; charset=utf-8",
        "JPG" | "JPEG" => "image/jpeg",
        "GIF" => "image/gif",
        "PNG" => "image/png",
        "BMP" => "image/bmp",
        _ => return None,
    })
}

/// Why a format cannot be sent, as a user-facing message.
pub fn unsupported_reason(fmt: &str) -> String {
    match fmt.to_ascii_uppercase().as_str() {
        "MOBI" | "AZW" | "AZW3" | "AZW4" | "PRC" => format!("E:KINDLE_FORMAT_RETIRED|{}", serde_json::json!({"fmt": fmt})),
        _ => format!("E:KINDLE_FORMAT_UNSUPPORTED|{}", serde_json::json!({"fmt": fmt})),
    }
}

/// The best sendable format among `formats` (upper-case), by [`PREFERRED`].
pub fn pick_format<'a>(formats: impl IntoIterator<Item = &'a str> + Clone) -> Option<&'a str> {
    PREFERRED.iter().find_map(|p| formats.clone().into_iter().find(|f| f.eq_ignore_ascii_case(p)))
}

/// Reject files Amazon will refuse for size (checked before and after preparing).
pub fn check_size(bytes: u64) -> Result<()> {
    if bytes == 0 {
        bail!("E:FILE_EMPTY");
    }
    if bytes > MAX_BYTES {
        bail!("E:KINDLE_TOO_BIG|{}", serde_json::json!({"mb": format!("{:.1}", bytes as f64 / 1048576.0)}));
    }
    Ok(())
}

/// Basic e-mail address check (one `@`, non-empty local part, dotted domain, no spaces/brackets).
pub fn valid_email(s: &str) -> bool {
    let s = s.trim();
    let Some((local, domain)) = s.split_once('@') else { return false };
    !local.is_empty()
        && local.len() <= 64
        && s.len() <= 254
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
        && !s.chars().any(|c| c.is_whitespace() || c.is_control() || "<>(),;:\"[]\\".contains(c))
}

/// Normalise and validate a Send-to-Kindle address (`name@kindle.com`).
pub fn kindle_address(s: &str) -> Result<String> {
    let a = s.trim().to_lowercase();
    if !valid_email(&a) {
        bail!("E:BAD_ADDRESS|{}", serde_json::json!({"addr": s.trim()}));
    }
    if !a.ends_with("@kindle.com") {
        bail!("E:NOT_KINDLE_ADDRESS");
    }
    Ok(a)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// Plain connection upgraded with STARTTLS (required; usually port 587).
    #[default]
    Starttls,
    /// TLS from the first byte (usually port 465).
    Tls,
    /// No encryption. Only for local test servers; the UI does not offer it.
    None,
}

/// The sender's SMTP account. The password is not part of it (OS keychain).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Smtp {
    /// Preset id the user picked ("gmail", "custom", …), informational.
    pub preset: String,
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    /// Sender address; empty = the username. Must be on Amazon's approved list.
    pub from: String,
}

impl Smtp {
    pub fn from_address(&self) -> &str {
        if self.from.trim().is_empty() {
            self.username.trim()
        } else {
            self.from.trim()
        }
    }
    pub fn validate(&self) -> Result<()> {
        let h = self.host.trim();
        if h.is_empty() || h.contains(|c: char| c.is_whitespace() || c == '/' || c == '@') {
            bail!("E:SMTP_HOST_REQUIRED");
        }
        if self.port == 0 {
            bail!("E:SMTP_PORT_REQUIRED");
        }
        if self.username.trim().is_empty() {
            bail!("E:SMTP_USER_REQUIRED");
        }
        if !valid_email(self.from_address()) {
            bail!("E:BAD_FROM_ADDRESS|{}", serde_json::json!({"addr": self.from_address()}));
        }
        Ok(())
    }
}

/// A common provider's SMTP settings. `id` keys the app-password hint in the UI.
#[derive(Clone, Debug, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub host: &'static str,
    pub port: u16,
    pub security: Security,
}

pub fn presets() -> Vec<Preset> {
    use Security::*;
    vec![
        Preset { id: "gmail", name: "Gmail", host: "smtp.gmail.com", port: 587, security: Starttls },
        Preset { id: "outlook", name: "Outlook / Hotmail", host: "smtp-mail.outlook.com", port: 587, security: Starttls },
        Preset { id: "icloud", name: "iCloud", host: "smtp.mail.me.com", port: 587, security: Starttls },
        Preset { id: "qq", name: "QQ 邮箱", host: "smtp.qq.com", port: 465, security: Tls },
        Preset { id: "163", name: "网易 163", host: "smtp.163.com", port: 465, security: Tls },
    ]
}

/// SMTP transport for `smtp` with `password`. `timeout` bounds each network step.
pub fn transport(smtp: &Smtp, password: &str, timeout: Duration) -> Result<SmtpTransport> {
    smtp.validate()?;
    let host = smtp.host.trim();
    let tls = || TlsParameters::new(host.to_string()).context("E:TLS_PARAMS");
    let b = SmtpTransport::builder_dangerous(host).port(smtp.port).tls(match smtp.security {
        Security::Starttls => Tls::Required(tls()?),
        Security::Tls => Tls::Wrapper(tls()?),
        Security::None => Tls::None,
    });
    // a neutral EHLO name: don't announce the computer's host name to the mail server
    let mut b = b.hello_name(ClientId::Domain("localhost".into())).timeout(Some(timeout));
    if !password.is_empty() {
        b = b.credentials(Credentials::new(smtp.username.trim().to_string(), password.to_string()));
    }
    Ok(b.build())
}

/// Turn a lettre error into a message a user can act on.
pub fn explain(e: &lettre::transport::smtp::Error) -> String {
    let s = e.to_string();
    let low = s.to_lowercase();
    if e.is_permanent() && (low.contains("auth") || low.contains("535") || low.contains("534") || low.contains("password") || low.contains("credentials")) {
        return format!("E:SMTP_AUTH|{}", serde_json::json!({"error": s}));
    }
    if e.is_timeout() {
        return format!("E:SMTP_TIMEOUT|{}", serde_json::json!({"error": s}));
    }
    if e.is_tls() {
        return format!("E:SMTP_TLS|{}", serde_json::json!({"error": s}));
    }
    if e.is_permanent() {
        return format!("E:SMTP_REJECTED|{}", serde_json::json!({"error": s}));
    }
    s
}

/// Connect, (STARTTLS,) log in and say goodbye. `Ok(())` means sending should work.
pub fn test_connection(smtp: &Smtp, password: &str, timeout: Duration) -> Result<()> {
    let t = transport(smtp, password, timeout)?;
    match t.test_connection() {
        Ok(true) => Ok(()),
        Ok(false) => bail!("E:SMTP_CONNECT|{}", serde_json::json!({"server": format!("{}:{}", smtp.host.trim(), smtp.port)})),
        Err(e) => bail!(explain(&e)),
    }
}

/// A file name safe for a mail attachment (keeps Unicode; strips path and control characters).
pub fn attachment_name(title: &str, ext: &str) -> String {
    let mut s: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s: String = s.chars().take(80).collect();
    let s = if s.trim().is_empty() { "book".to_string() } else { s.trim().to_string() };
    format!("{s}.{}", ext.to_lowercase())
}

/// The message Amazon receives: a short text part and the book as attachment.
pub fn build_message(from: &str, to: &str, title: &str, file_name: &str, mime: &str, bytes: Vec<u8>) -> Result<Message> {
    let from: Mailbox = from.parse().with_context(|| format!("E:BAD_FROM|{}", serde_json::json!({"addr": from})))?;
    let to: Mailbox = to.parse().with_context(|| format!("E:BAD_TO|{}", serde_json::json!({"addr": to})))?;
    let ct = ContentType::parse(mime).map_err(|e| anyhow::anyhow!("{mime}: {e}"))?;
    let subject: String = title.chars().filter(|c| !c.is_control()).take(120).collect();
    Ok(Message::builder()
        .from(from)
        .to(to)
        .subject(subject)
        .multipart(MultiPart::mixed().singlepart(SinglePart::plain("Sent from Shelfmere.".to_string())).singlepart(Attachment::new(file_name.to_string()).body(bytes, ct)))?)
}

/// What to send.
pub struct Outgoing<'a> {
    pub to: &'a str,
    pub title: &'a str,
    pub file: &'a Path,
    /// Upper-case format (EPUB, PDF, …).
    pub format: &'a str,
}

/// Check type and size, read the file, build and send the message over `t`.
pub fn send(t: &SmtpTransport, from: &str, o: &Outgoing) -> Result<()> {
    let mime = mime_for(o.format).ok_or_else(|| anyhow::anyhow!(unsupported_reason(o.format)))?;
    let len = std::fs::metadata(o.file).with_context(|| format!("{}", o.file.display()))?.len();
    check_size(len)?;
    let bytes = std::fs::read(o.file).with_context(|| format!("{}", o.file.display()))?;
    let name = attachment_name(o.title, o.format);
    let m = build_message(from, o.to, o.title, &name, mime, bytes)?;
    t.send(&m).map_err(|e| anyhow::anyhow!(explain(&e)))?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn addresses() {
        assert_eq!(kindle_address("  Me_123@Kindle.com ").unwrap(), "me_123@kindle.com");
        for bad in ["me@gmail.com", "@kindle.com", "me@@kindle.com", "me kindle@kindle.com", "me@kindle.com.evil.org", "", "me<x>@kindle.com"] {
            assert!(kindle_address(bad).is_err(), "{bad}");
        }
        assert!(valid_email("a.b+c@mail.example.org"));
        for bad in ["a@b", "a@.b.c", "a@b..c", "a@b.c.", "ab.c", "a b@c.d", "a@b@c.d"] {
            assert!(!valid_email(bad), "{bad}");
        }
    }

    #[test]
    fn mime_types_and_formats() {
        assert_eq!(mime_for("epub"), Some("application/epub+zip"));
        assert_eq!(mime_for("PDF"), Some("application/pdf"));
        assert_eq!(mime_for("DOCX").unwrap(), "application/vnd.openxmlformats-officedocument.wordprocessingml.document");
        assert!(mime_for("TXT").unwrap().starts_with("text/plain"));
        assert!(mime_for("PNG").is_some() && mime_for("HTM").is_some() && mime_for("RTF").is_some());
        for no in ["MOBI", "AZW3", "CBZ", "FB2", "KEPUB"] {
            assert!(mime_for(no).is_none(), "{no}");
        }
        assert!(unsupported_reason("MOBI").starts_with("E:KINDLE_FORMAT_RETIRED|"));
        assert!(unsupported_reason("CBZ").starts_with("E:KINDLE_FORMAT_UNSUPPORTED|"));
        assert_eq!(pick_format(["MOBI", "PDF", "EPUB"]), Some("EPUB"));
        assert_eq!(pick_format(["AZW3", "PDF"]), Some("PDF"));
        assert_eq!(pick_format(["AZW3", "MOBI"]), None);
    }

    #[test]
    fn size_limit() {
        assert!(check_size(1).is_ok());
        assert!(check_size(MAX_BYTES).is_ok());
        let e = check_size(MAX_BYTES + 1).unwrap_err().to_string();
        assert!(e.starts_with("E:KINDLE_TOO_BIG|"), "{e}");
        assert!(check_size(0).is_err());
    }

    #[test]
    fn names_and_settings() {
        assert_eq!(attachment_name("活着 / To Live: a\nnovel", "EPUB"), "活着 To Live a novel.epub");
        assert_eq!(attachment_name("  ", "pdf"), "book.pdf");
        let mut s = Smtp { host: "smtp.example.org".into(), port: 587, username: "me@example.org".into(), ..Default::default() };
        assert!(s.validate().is_ok());
        assert_eq!(s.from_address(), "me@example.org");
        s.username = "me".into();
        assert!(s.validate().is_err(), "user name is not an address and no from given");
        s.from = "me@example.org".into();
        assert!(s.validate().is_ok());
        s.host = "smtp example".into();
        assert!(s.validate().is_err());
        assert!(presets().iter().all(|p| p.port == 587 || p.port == 465));
        let j: Smtp = serde_json::from_str(r#"{"host":"h.example","port":465,"security":"tls","username":"u@x.org"}"#).unwrap();
        assert_eq!(j.security, Security::Tls);
    }

    /// A tiny in-process SMTP server (plain text, accepts AUTH PLAIN with the
    /// given password). Records the commands and the DATA payload.
    pub(crate) struct FakeSmtp {
        pub port: u16,
        pub log: Arc<Mutex<Vec<String>>>,
        pub data: Arc<Mutex<Vec<String>>>,
    }

    pub(crate) fn fake_smtp(password: &'static str) -> FakeSmtp {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let data = Arc::new(Mutex::new(Vec::new()));
        let (lg, dt) = (log.clone(), data.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(s) = s else { return };
                let (lg, dt) = (lg.clone(), dt.clone());
                std::thread::spawn(move || {
                    let mut w = s.try_clone().unwrap();
                    let mut r = BufReader::new(s);
                    let _ = w.write_all(b"220 fake ESMTP\r\n");
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if r.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        let cmd = line.trim_end().to_string();
                        lg.lock().unwrap().push(cmd.clone());
                        let up = cmd.to_uppercase();
                        let reply: &[u8] = if up.starts_with("EHLO") {
                            b"250-fake\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n"
                        } else if up.starts_with("AUTH PLAIN") {
                            let ok = cmd.split_whitespace().nth(2).map(|b| decode_b64(b).ends_with(password.as_bytes())).unwrap_or(false);
                            if ok { b"235 ok\r\n" } else { b"535 5.7.8 Authentication credentials invalid\r\n" }
                        } else if up.starts_with("MAIL") || up.starts_with("RCPT") || up.starts_with("RSET") || up.starts_with("NOOP") {
                            b"250 ok\r\n"
                        } else if up == "DATA" {
                            let _ = w.write_all(b"354 go\r\n");
                            let mut body = String::new();
                            loop {
                                line.clear();
                                if r.read_line(&mut line).unwrap_or(0) == 0 {
                                    return;
                                }
                                if line == ".\r\n" {
                                    break;
                                }
                                body.push_str(&line);
                            }
                            dt.lock().unwrap().push(body);
                            b"250 queued\r\n"
                        } else if up == "QUIT" {
                            let _ = w.write_all(b"221 bye\r\n");
                            return;
                        } else {
                            b"502 no\r\n"
                        };
                        let _ = w.write_all(reply);
                    }
                });
            }
        });
        FakeSmtp { port, log, data }
    }

    fn decode_b64(s: &str) -> Vec<u8> {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let (mut buf, mut bits) = (0u32, 0);
        for c in s.bytes().filter(|&c| c != b'=') {
            let Some(v) = A.iter().position(|&a| a == c) else { continue };
            buf = (buf << 6) | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
        out
    }

    fn local(port: u16) -> Smtp {
        Smtp { preset: "custom".into(), host: "127.0.0.1".into(), port, security: Security::None, username: "sender@example.org".into(), from: String::new() }
    }

    #[test]
    fn sends_through_fake_server() {
        let srv = fake_smtp("app-pass");
        let smtp = local(srv.port);
        test_connection(&smtp, "app-pass", Duration::from_secs(5)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("b.epub");
        std::fs::write(&f, b"PK fake epub bytes").unwrap();
        let t = transport(&smtp, "app-pass", Duration::from_secs(5)).unwrap();
        send(&t, smtp.from_address(), &Outgoing { to: "reader_1@kindle.com", title: "活着", file: &f, format: "EPUB" }).unwrap();
        let log = srv.log.lock().unwrap().join("\n");
        assert!(log.contains("EHLO localhost"), "{log}");
        assert!(log.contains("MAIL FROM:<sender@example.org>"), "{log}");
        assert!(log.contains("RCPT TO:<reader_1@kindle.com>"), "{log}");
        let data = srv.data.lock().unwrap();
        assert_eq!(data.len(), 1);
        assert!(data[0].contains("application/epub+zip"), "{}", data[0]);
        assert!(data[0].contains("attachment"), "{}", data[0]);
    }

    #[test]
    fn wrong_password_and_refusals() {
        let srv = fake_smtp("right");
        let smtp = local(srv.port);
        let e = test_connection(&smtp, "wrong", Duration::from_secs(5)).unwrap_err().to_string();
        assert!(e.starts_with("E:SMTP_AUTH|"), "{e}");
        // refused before any network use: unsupported type, too big
        let dir = tempfile::tempdir().unwrap();
        let t = transport(&smtp, "right", Duration::from_secs(5)).unwrap();
        let mobi = dir.path().join("b.mobi");
        std::fs::write(&mobi, b"x").unwrap();
        let e = send(&t, "sender@example.org", &Outgoing { to: "r@kindle.com", title: "x", file: &mobi, format: "MOBI" }).unwrap_err().to_string();
        assert!(e.contains("E:KINDLE_FORMAT_RETIRED"), "{e}");
        let big = dir.path().join("big.pdf");
        std::fs::File::create(&big).unwrap().set_len(MAX_BYTES + 1).unwrap();
        let e = send(&t, "sender@example.org", &Outgoing { to: "r@kindle.com", title: "x", file: &big, format: "PDF" }).unwrap_err().to_string();
        assert!(e.contains("E:KINDLE_TOO_BIG"), "{e}");
        assert!(srv.data.lock().unwrap().is_empty());
    }

    #[test]
    fn no_server_is_a_clear_error() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l); // nothing listens there now
        assert!(test_connection(&local(port), "x", Duration::from_secs(2)).is_err());
    }
}
