//! Getting books and notes out of Bookshelf (M3).
//!
//! * [`kindle`] — Send to Kindle by e-mail (F-302): address validation, the
//!   formats Amazon accepts, the 50 MB limit, SMTP presets and sending (lettre,
//!   rustls; never OpenSSL).
//! * [`convert`] — the user's own Calibre `ebook-convert` (F-305, ADR-0012):
//!   detection, running it with progress and cancel.
//! * [`notes`] — notes export behind a small [`notes::Exporter`] trait
//!   (F-306 degraded to export per ADR-0018 until a myatoms API exists).
//!
//! No UI and no app state here, so everything is testable without Tauri.
//! User-facing error texts are Chinese source strings like the rest of the
//! Rust side.

pub mod convert;
pub mod kindle;
pub mod notes;
