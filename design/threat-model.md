# Threat model

`laravel-rust-csv` parses untrusted CSV uploads and generates CSV exports (including HTTP downloads and streamed responses) for Laravel for Rust applications.

## Trust boundaries

| Trusted | Untrusted |
| --- | --- |
| Application configuration (`CsvConfig`, `Limits`, `EscapeFormula`, `CsvControl`, `Statement` queries constructed by server code) | Uploaded CSV bytes, file sizes, client filenames, line endings, quoting, BOMs, and charset encodings submitted in HTTP requests |
| Server-chosen download filenames and column headers (still validated against header injection) | Cell values written to CSV exports when derived from user input (potential spreadsheet formula payloads, control characters, or embedded newlines) |

Adversaries:

- A remote uploader submitting oversized files, single multi-megabyte lines without newlines, deeply wide rows with tens of thousands of columns, malformed unclosed quotes, invalid UTF-8 / truncated multibyte sequences, or symlink/special-file paths if misrouted.
- An attacker planting spreadsheet formulas (`=CMD|...`, `+...`, `-...`, `@...`, `\t=...`, `\r=...`, or leading-whitespace/newline variants) in user-editable fields that an administrator later exports to CSV and opens in Excel, LibreOffice Calc, or Google Sheets.
- A remote caller influencing download filenames or `Content-Type` headers to inject CRLF headers or path separators, or submitting untrusted CSV cells rendered via `HtmlConverter` / `XmlConverter` (XSS / XML injection) or `Comparison::Regexp` (regex DoS).

## Assets

- Server memory and worker availability: untrusted CSV uploads must never trigger unbounded allocations, OOM, panics, or catastrophic backtracking.
- Spreadsheet user safety: exported CSV cells must not execute formulas in spreadsheet applications when formula escaping is enabled (and Laravel download/streaming helpers enable formula escaping by default).
- HTTP response integrity: `Content-Disposition` and `Content-Type` headers must never allow CRLF header injection or directory separators in filenames.
- Output markup integrity: HTML and XML converters must escape text nodes and validate element/attribute names.
- Server filesystem confidentiality: upload helpers accept only `laravel_rust::http::UploadedFile`, verify file size before reading, open regular files safely without following symlinks on Unix (`O_NOFOLLOW | O_NONBLOCK` + `fstat` regular-file check), and enforce hard byte caps during streaming reads.

## Threats and mitigations

| Threat | Mitigation | Where |
| --- | --- | --- |
| CSV / spreadsheet formula injection on export | `EscapeFormula` implements `league/csv` 9.31.1 escaping (`=`, `-`, `+`, `@`, `\t`, `\r`, plus doubling the escape prefix `'` for lossless round-tripping). `EscapeFormula::strict()` additionally neutralizes leading UTF-8 BOMs (`\u{FEFF}`) and ASCII whitespace / `\n` / `\x0B` / `\x0C` before formula triggers and `|` / `;` triggers if configured. `CsvDownload` and `CsvStream` enable formula escaping by default via `CsvConfig::escape_formulas = true`, require RFC 4180 `escape = None`, and reject `Quoting::None` and `Quoting::EscapeOnly` while formula escaping is active so backslash-escaped quotes cannot break spreadsheet cell boundaries. | `crates/laravel-rust-csv-core/src/escape_formula.rs`, `crates/laravel-rust-csv/src/response.rs`, `crates/laravel-rust-csv/src/config.rs` |
| Formula-escaping bypass via formatter ordering | Documentation and `CsvDownload`/`CsvStream` apply `EscapeFormula` as the final formatter stage so upstream trim/transform formatters cannot strip leading whitespace and re-expose a leading formula trigger. | `crates/laravel-rust-csv/src/response.rs`, `docs/security.md` |
| Memory exhaustion from unbounded fields, rows, columns, or input size on untrusted uploads | `Limits` enforces bounded caps by default (`Limits::default()` for core `Reader` and stricter `Limits::strict()` for HTTP uploads): `max_field_bytes`, `max_record_bytes`, `max_fields_per_record`, `max_records`, `max_input_bytes`, and `max_sort_records`. Checks happen incrementally per byte/field/record before allocation grows, failing closed with `CsvError::LimitExceeded`. Trusted batch jobs may opt in to `Limits::unlimited()`. | `crates/laravel-rust-csv-core/src/limits.rs`, `crates/laravel-rust-csv-core/src/reader.rs`, `crates/laravel-rust-csv-core/src/statement.rs`, `crates/laravel-rust-csv/src/upload.rs` |
| Unbounded memory from `Statement::order_by` or `Buffer` | `Statement::process` enforces `Limits::max_sort_records` when sorting requires buffering rows in memory; `Buffer` enforces configured `Limits`. Streaming `Reader::records()` and `CsvStream` process one record at a time without buffering the full document. | `crates/laravel-rust-csv-core/src/statement.rs`, `crates/laravel-rust-csv-core/src/buffer.rs`, `crates/laravel-rust-csv/src/response.rs` |
| Parser crash, panic, or infinite loop on malformed CSV, unclosed quotes, or invalid charset bytes | Pure-Rust `#![forbid(unsafe_code)]` byte state machine with `clippy::unwrap_used = "deny"` and `clippy::expect_used = "deny"`. Fuzz targets exercise the CSV parser, BOM/charset decoder, `FragmentFinder`, and `EscapeFormula` against adversarial byte sequences. | `crates/laravel-rust-csv-core/src/reader.rs`, `crates/laravel-rust-csv-core/src/bom.rs`, `crates/laravel-rust-csv-core/src/charset.rs`, `fuzz/` |
| HTTP header injection or path traversal in download filenames | `HttpHeaders::for_file_download` rejects empty or CR/LF-containing `Content-Type`, rejects `/` and `\` (and NUL/control bytes) in filenames, strips unsafe bytes for the ASCII fallback `filename="..."`, and RFC 6266 percent-encodes `filename*=UTF-8''...`. `CsvDownload` and `CsvStream` also set `X-Content-Type-Options: nosniff`. | `crates/laravel-rust-csv-core/src/http_headers.rs`, `crates/laravel-rust-csv/src/response.rs` |
| Symlink or FIFO attacks on uploaded files | `CsvUpload` accepts only `UploadedFile`, checks `uploaded.size()` upfront, opens on Unix with `O_NOFOLLOW | O_NONBLOCK`, verifies `metadata.is_file()` on the open descriptor, and wraps the reader with `std::io::Read::take(max_input_bytes + 1)` so concurrent growth cannot bypass the byte cap. | `crates/laravel-rust-csv/src/upload.rs` |
| Regex Denial of Service (ReDoS) in `Statement` `REGEXP` predicates | Uses Rust's linear-time `regex` crate with explicit compiled-pattern size limits (`size_limit` / `dfa_size_limit`) instead of backtracking PCRE engines. | `crates/laravel-rust-csv-core/src/statement.rs` |
| HTML/XSS or XML injection in converters | `HtmlConverter` and `XmlConverter` escape all text node and attribute values (`&`, `<`, `>`, `"`, `'`) and strictly validate HTML/XML element and attribute names (rejecting whitespace, control characters, and invalid XML Name characters). | `crates/laravel-rust-csv-core/src/converters.rs` |
| Sensitive CSV cell contents leaking into logs or error messages | Typed `CsvError` variants report structural context (row/offset, limit kind, header name) without dumping full raw CSV rows or uploaded file contents into default error strings or logs. | `crates/laravel-rust-csv-core/src/error.rs` |

## Assumptions

- Laravel for Rust's HTTP server enforces request body size limits before persisting multipart uploads to temporary files.
- Applications that render CSV downloads in browsers rely on `Content-Disposition: attachment` and `X-Content-Type-Options: nosniff` so browsers download rather than sniff/execute content.
- Applications exporting CSVs directly via `laravel-rust-csv-core::Writer` without the Laravel adapter must attach `EscapeFormula` explicitly if the data originates from untrusted users and may be opened in spreadsheet software.

## Pre-release verification

Before releasing, run the independent `review-port` audit, the independent security review, all PHP conformance and security tests, and the fuzz targets over their committed seed corpora.
