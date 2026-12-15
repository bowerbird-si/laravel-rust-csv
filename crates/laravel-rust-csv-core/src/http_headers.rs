use crate::{CsvError, Result};
use std::fmt::Write as _;

/// CSV download response metadata equivalent to PHP's `HttpHeaders`.
pub struct HttpHeaders;

impl HttpHeaders {
    /// Generates RFC 6266 header values like PHP's `HttpHeaders::forFileDownload`.
    ///
    /// For example, `HttpHeaders::for_file_download("report.csv", "text/csv")`
    /// produces a Content-Disposition attachment.
    pub fn for_file_download(filename: &str, content_type: &str) -> Result<Vec<(&'static str, String)>> {
        if content_type.trim().is_empty() || content_type.chars().any(char::is_control) {
            return Err(CsvError::InvalidArgument(
                "The content type must be a non-empty value without CR or LF characters.",
            ));
        }
        if filename.is_empty() {
            return Ok(Vec::new());
        }
        if filename.contains(['/', '\\']) || filename.chars().any(char::is_control) {
            return Err(CsvError::InvalidArgument(
                "The filename cannot contain path separators or control characters.",
            ));
        }
        let fallback: String = filename
            .chars()
            .filter(|ch| ch.is_ascii() && *ch != '%')
            .collect();
        let mut disposition = format!("attachment; filename=\"{}\"", fallback.replace('"', "\\\""));
        if filename != fallback {
            disposition.push_str("; filename*=UTF-8''");
            for byte in filename.bytes() {
                if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
                    disposition.push(char::from(byte));
                } else {
                    let _ = write!(disposition, "%{byte:02x}");
                }
            }
        }
        Ok(vec![
            ("content-type", content_type.to_owned()),
            ("content-transfer-encoding", "binary".to_owned()),
            ("content-description", "File Transfer".to_owned()),
            ("content-disposition", disposition),
        ])
    }
}
