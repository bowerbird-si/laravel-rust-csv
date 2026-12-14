//! Rust port of league/csv: RFC 4180 streaming CSV reader, writer, Statement queries, header mapping, BOM and charset handling, and formula-injection escaping.
//!
//! Upstream: <https://github.com/thephpleague/csv>
//!
//! ```
//! assert_eq!(laravel_rust_csv::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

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
