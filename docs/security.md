# Security

Trust boundaries, CSV formula-injection defenses, resource limits on untrusted uploads, header-injection checks, and application responsibilities.

This package is marked `security_sensitive = true`. See [the threat model](../design/threat-model.md) for the full threat table and [SECURITY.md](../SECURITY.md) for reporting vulnerabilities privately.

## Trust boundaries

- **Untrusted inputs:** uploaded CSV files, file sizes, client filenames, line endings, BOMs, character encodings, and user-authored cell values exported into CSV downloads.
- **Trusted inputs:** application configuration (`CsvConfig`, `Limits`, `CsvControl`, `Statement` queries built by application code).

## What the package enforces

### Spreadsheet formula-injection defense

- `EscapeFormula::new()` prefixes cells starting with `=`, `-`, `+`, `@`, `\t`, `\r`, or the escape character itself (`'`) with `'`, matching `league/csv` 9.31.1 and supporting lossless round-tripping via `unescape_record`.
- `EscapeFormula::strict()` recognizes the full-width triggers `＝`, `＋`, `－`, and `＠`. It also checks for formula triggers after leading BOM characters (U+FEFF) and ASCII whitespace. [OWASP CSV Injection](https://community.owasp.org/attacks/CSV_Injection)
- `CsvDownload` and `CsvStreamBuilder` apply strict escaping after all application formatters. A single-field first record starting with case-insensitive `sep=` is prefixed with an apostrophe even when preceded by a BOM, whitespace, or a quote. This prevents a spreadsheet from treating the record as a delimiter directive.
- Protected HTTP exports require `escape(None)` for RFC 4180 double-quote escaping, double-quote enclosure, a comma, semicolon, or tab delimiter, and `Quoting::Minimal`, `Quoting::All`, or `Quoting::NonNumeric`. Use LF or CRLF endings, a UTF-8 BOM or no BOM, and strict formula escaping with the default apostrophe prefix. Other combinations produce `CsvError::InvalidArgument`.
- For core `Writer`, explicitly set `.escape(None)?` and match the HTTP dialect above. Use `.formula_escaper(EscapeFormula::strict())` to apply the guard after application formatters and cover the first record.

### Resource limits

- `Limits::default()` caps fields at 1 MiB, records at 4 MiB, columns at 4096, records at 1,000,000, sorting at 100,000 rows, and regular expressions at 256 KiB. `Limits::strict()` uses 64 KiB, 256 KiB, 256 columns, 50,000 records, 50,000 sorted rows, and 64 KiB respectively.
- Raw input, materialized data, and buffered output have independent caps. Each defaults to 64 MiB with `Limits::default()` and 10 MiB with `Limits::strict()`. Materialized-data accounting includes record storage, all field slots (including empty and missing fields), string bytes, and allocated keys. A single budget covers all fragments returned by one matching call.
- HTML, JSON, and XML converters inherit `max_output_bytes` from the reader and accept a per-converter override. Escapes, repeated header keys, and document structure all count toward that cap. Charset conversion checks the same kind of cap as it decodes and encodes fixed-size chunks. `CsvUpload` passes its input and output limits to the transcoder.
- Both HTTP export builders check field count, field bytes, and record bytes while collecting inputs and encoding output. Encoded record size includes quoting, separators, and line endings. A rejected record emits no bytes. Buffered downloads also cap stored rows and total output. Streamed exports send completed records in chunks of 1 KiB to 64 KiB, apart from the final chunk, which may be smaller.
- Exceeding these caps returns `CsvError::LimitExceeded { kind, limit }`. Choose `LimitKind::OutputBytes` or `LimitKind::MaterializedBytes` when handling conversion and table allocation errors.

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
- Both crates forbid `unsafe` code (`#![forbid(unsafe_code)]`) and deny `unwrap`/`expect` in library code. Five libFuzzer targets under `fuzz/` cover CSV parsing, BOM and charset decoding, RFC 7111 fragments and HTTP headers, formula escaping, and typed deserialization.

## What your application must still do

- **Validate multipart requests at the HTTP layer:** set framework upload size limits (for example `max_kilobytes(...)`) and authenticate/authorize import and export endpoints.
- **Do not pass untrusted strings to `Statement` regex or `Reader::from_path`:** `Reader::from_path` is intended for trusted server-side paths; use `CsvUpload` for HTTP uploads.
- **Avoid logging raw CSV records:** log only row counts, offsets, and error categories when diagnosing import failures.
- **Do not expose `Limits::unlimited()` to remote users:** reserve `Limits::unlimited()` for trusted local batch jobs.
