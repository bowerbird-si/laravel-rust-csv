//! Rust port of league/csv: RFC 4180 streaming CSV reader, writer, Statement queries, header mapping, BOM and charset handling, and formula-injection escaping.
//!
//! Upstream: <https://github.com/thephpleague/csv>.
//!
//! Return [`CsvDownload`] from a Laravel route for a buffered export, or use
//! [`CsvStreamBuilder`] to export records as they become available.
//!
//! ```
//! use laravel::http::IntoResponse;
//! use laravel_rust_csv::{CsvDownload, CsvError};
//!
//! async fn inventory() -> Result<impl IntoResponse, CsvError> {
//!     Ok(CsvDownload::new("inventory.csv")?
//!         .header(["item", "count"])
//!         .record(["folder", "5"]))
//! }
//! ```
//!
//! Open multipart uploads with [`CsvUpload`]. Register [`CsvServiceProvider`]
//! to use the same [`CsvConfig`] settings for each route.
//!
//! ```
//! assert_eq!(laravel_rust_csv::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod config;
mod provider;
mod response;
mod upload;

pub use laravel_rust_csv_core::*;

pub use config::{ConfigError, CsvConfig};
pub use provider::{CsvService, CsvServiceProvider};
pub use response::{CsvDownload, CsvStream, CsvStreamBuilder, CsvStreamWriter};
pub use upload::CsvUpload;

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_csv::version().is_empty());
/// ```
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
