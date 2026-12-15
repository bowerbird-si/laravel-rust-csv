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
| CSV / spreadsheet formula injection on export | Protected `CsvDownload` and `CsvStream` require strict formula escaping with an apostrophe prefix. Strict mode recognizes full-width `＝`, `＋`, `－`, and `＠`, checks for formula triggers after a BOM and ASCII whitespace, and guards case-insensitive `sep=` in a single-field first record even if quoted or BOM-prefixed. The export dialect uses double-quote enclosure, no backslash escape, comma, semicolon, or tab delimiters, minimal, all, or nonnumeric quoting, LF or CRLF endings, and UTF-8 with an optional UTF-8 BOM. | `escape_formula.rs`, `response.rs`, `config.rs` |
| Formula-escaping bypass via formatter ordering | Documentation and `CsvDownload`/`CsvStream` apply `EscapeFormula` as the final formatter stage so upstream trim/transform formatters cannot strip leading whitespace and re-expose a leading formula trigger. | `crates/laravel-rust-csv/src/response.rs`, `docs/security.md` |
| Memory exhaustion from unbounded fields, rows, columns, or input size on untrusted uploads | `Limits` enforces bounded caps by default (`Limits::default()` for core `Reader` and stricter `Limits::strict()` for HTTP uploads): `max_field_bytes`, `max_record_bytes`, `max_fields_per_record`, `max_records`, `max_input_bytes`, and `max_sort_records`. Checks happen incrementally per byte/field/record before allocation grows, failing closed with `CsvError::LimitExceeded`. Trusted batch jobs may opt in to `Limits::unlimited()`. | `crates/laravel-rust-csv-core/src/limits.rs`, `crates/laravel-rust-csv-core/src/reader.rs`, `crates/laravel-rust-csv-core/src/statement.rs`, `crates/laravel-rust-csv/src/upload.rs` |
| Memory amplification while materializing records | `max_materialized_bytes` counts resident records, every field slot, owned cell bytes, and allocated headers and keys. Late-header buffering, Statement queries, Reader table operations, and Buffer enforce this bound. Fragment projections share a single budget across all returned fragments and charge each row before copying its projected fields. | `record.rs`, `reader.rs`, `statement.rs`, `fragment.rs`, `buffer.rs` |
| Converter output amplification | `max_output_bytes` caps buffered JSON, HTML, and XML as converters append each escaped value, repeated key, and structural token. Charset converters check input separately and cap output during fixed-size decoding and encoding. `CsvUpload` passes both limits to the transcoder. | `converters.rs`, `charset.rs`, `upload.rs` |
| Oversized HTTP export records | Field bytes, record bytes, and field count are checked during collection. The writer also checks the formatted fields and encoded record bytes before sending a record. Buffered downloads cap cumulative stored rows and output bytes. Streamed downloads stage at most one bounded record plus any pending output chunk. | `writer.rs`, `response.rs` |
| Parser crash, panic, or infinite loop on malformed CSV, unclosed quotes, or invalid charset bytes | Pure-Rust `#![forbid(unsafe_code)]` byte state machine with `clippy::unwrap_used = "deny"` and `clippy::expect_used = "deny"`. Fuzz targets exercise the CSV parser, BOM/charset decoder, `FragmentFinder`, `EscapeFormula`, and serde deserialization against adversarial byte sequences. | `crates/laravel-rust-csv-core/src/reader.rs`, `crates/laravel-rust-csv-core/src/bom.rs`, `crates/laravel-rust-csv-core/src/charset.rs`, `fuzz/` |
| HTTP header injection or path traversal in download filenames | `HttpHeaders::for_file_download` rejects empty or CR/LF-containing `Content-Type`, rejects `/` and `\` (and NUL/control bytes) in filenames, strips unsafe bytes for the ASCII fallback `filename="..."`, and RFC 6266 percent-encodes `filename*=UTF-8''...`. `CsvDownload` and `CsvStream` also set `X-Content-Type-Options: nosniff`. | `crates/laravel-rust-csv-core/src/http_headers.rs`, `crates/laravel-rust-csv/src/response.rs` |
| Symlink or FIFO attacks on uploaded files | `CsvUpload` accepts only `UploadedFile`, checks `uploaded.size()` upfront, opens on Unix with `O_NOFOLLOW | O_NONBLOCK`, verifies `metadata.is_file()` on the open descriptor, and wraps the reader with `std::io::Read::take(max_input_bytes + 1)` so concurrent growth cannot bypass the byte cap. | `crates/laravel-rust-csv/src/upload.rs` |
| Regex Denial of Service (ReDoS) in `Statement` `REGEXP` predicates | Uses Rust's linear-time `regex` crate with explicit compiled-pattern size limits (`size_limit` / `dfa_size_limit`) instead of backtracking PCRE engines. | `crates/laravel-rust-csv-core/src/statement.rs` |
| HTML/XSS or XML injection in converters | `HtmlConverter` and `XmlConverter` escape all text node and attribute values (`&`, `<`, `>`, `"`, `'`) and strictly validate HTML/XML element and attribute names (rejecting whitespace, control characters, and invalid XML Name characters). | `crates/laravel-rust-csv-core/src/converters.rs` |
| Sensitive CSV cell contents leaking into logs or error messages | Typed `CsvError` variants report structural context (row/offset, limit kind, header name) without dumping full raw CSV rows or uploaded file contents into default error strings or logs. | `crates/laravel-rust-csv-core/src/error.rs` |

## Assumptions

- Laravel for Rust's HTTP server enforces request body size limits before persisting multipart uploads to temporary files.
- Applications that render CSV downloads in browsers rely on `Content-Disposition: attachment` and `X-Content-Type-Options: nosniff` so browsers download rather than sniff/execute content.
- Applications exporting untrusted CSV data directly with the core `Writer` must select the protected dialect, explicitly call `.escape(None)?`, and use `.formula_escaper(EscapeFormula::strict())` so first-record protection runs after application formatters.

## Pre-release verification

Before releasing, run the independent `review-port` audit, the independent security review, all PHP conformance and security tests, and the fuzz targets over their committed seed corpora.
