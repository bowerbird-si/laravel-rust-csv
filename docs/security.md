# Security

Trust boundaries, CSV formula-injection defenses, resource limits on untrusted uploads, header-injection checks, and application responsibilities.

This package is marked `security_sensitive = true`. See [the threat model](../design/threat-model.md) for the full threat table and [SECURITY.md](../SECURITY.md) for reporting vulnerabilities privately.

## Trust boundaries

- **Untrusted inputs:** uploaded CSV files, file sizes, client filenames, line endings, BOMs, character encodings, and user-authored cell values exported into CSV downloads.
- **Trusted inputs:** application configuration (`CsvConfig`, `Limits`, `CsvControl`, `Statement` queries built by application code).

## What the package enforces

### Spreadsheet formula-injection defense

- `EscapeFormula::new()` prefixes cells starting with `=`, `-`, `+`, `@`, `\t`, `\r`, or the escape character itself (`'`) with `'`, matching `league/csv` 9.31.1 and supporting lossless round-tripping via `unescape_record`.
- `EscapeFormula::strict()` additionally inspects past leading UTF-8 BOMs (`\u{FEFF}`) and ASCII whitespace (` `, `\t`, `\r`, `\n`, `\x0B`, `\x0C`) so payloads such as `"\u{FEFF}=1+1"`, `" =SUM(A1)"`, or `"\n+1+1"` are also escaped.
- `CsvDownload` and `CsvStreamBuilder` enable `EscapeFormula::strict()` by default (`CSV_ESCAPE_FORMULAS=true`), apply it as the final formatter stage, and require RFC 4180 quoting (`escape = None`, rejecting `Quoting::None` and `Quoting::EscapeOnly`) while formula escaping is enabled so backslash-escaped quotes cannot break cell boundaries in Excel.

### Bounded resource limits on untrusted uploads

- `Limits::default()` bounds `Reader` and `Statement` operations (`1 MiB` field, `4 MiB` record, `4096` columns, `1,000,000` records, `64 MiB` input, `100,000` sorted records, `256 KiB` regex).
- `Limits::strict()` (used by default in `CsvUpload` and `CsvConfig`) tightens those caps for HTTP uploads (`64 KiB` field, `256 KiB` record, `256` columns, `50,000` records, `10 MiB` input, `50,000` sorted records, `64 KiB` regex).
- All limits are checked incrementally before allocations grow and fail closed with `CsvError::LimitExceeded { kind, limit }`.
- `Reader::from_reader` and `CsvUpload::open` (UTF-8 path) stream from disk without loading the whole file into memory. `CsvStreamBuilder` flushes chunked exports in bounded `1 KiB..=64 KiB` buffers.

### Upload file handling

- `CsvUpload::open` accepts only `laravel::http::UploadedFile`, never raw string paths from request parameters.
- Reported `UploadedFile::size()` is checked against `max_input_bytes` before opening the file.
- On Unix, the temporary file is opened with `O_NOFOLLOW | O_NONBLOCK` and checked with `metadata.is_file()` on the opened descriptor so symlinks, directories, FIFOs, sockets, and device nodes are rejected without blocking.
- Reads are wrapped in a hard byte counter capped at `max_input_bytes` so concurrent file growth cannot bypass the limit.

### HTTP headers, markup, regex, and logs

- `HttpHeaders::for_file_download` rejects empty or CR/LF-containing `Content-Type` values and rejects `/`, `\`, and control bytes in filenames. `CsvDownload` and `CsvStream` also send `X-Content-Type-Options: nosniff`.
- `HtmlConverter` and `XmlConverter` escape text nodes and attribute values and validate HTML/XML element and attribute names.
- `Comparison::Regexp` and `Comparison::NotRegexp` use Rust's linear-time `regex` engine with compiled-size bounds (`Limits::max_regex_size_bytes`) rather than a backtracking engine.
- `CsvError` reports structural failure details (limit kind, offset, validator name) without dumping untrusted CSV cell payloads into error strings.
- Both crates forbid `unsafe` code (`#![forbid(unsafe_code)]`) and deny `unwrap`/`expect` in library code. Four libFuzzer targets under `fuzz/` cover CSV parsing, BOM/charset decoding, RFC 7111 fragments and HTTP headers, and formula escaping.

## What your application must still do

- **Validate multipart requests at the HTTP layer:** set framework upload size limits (for example `max_kilobytes(...)`) and authenticate/authorize import and export endpoints.
- **Keep formula escaping enabled for spreadsheet exports:** if you write exports directly with `laravel-rust-csv-core::Writer`, attach `EscapeFormula::strict()` as the last formatter.
- **Do not pass untrusted strings to `Statement` regex or `Reader::from_path`:** `Reader::from_path` is intended for trusted server-side paths; use `CsvUpload` for HTTP uploads.
- **Avoid logging raw CSV records:** log only row counts, offsets, and error categories when diagnosing import failures.
- **Do not expose `Limits::unlimited()` to remote users:** reserve `Limits::unlimited()` for trusted local batch jobs.
