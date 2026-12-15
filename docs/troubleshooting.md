# Troubleshooting

Diagnose common `CsvError`, `LimitKind`, `ConfigError`, encoding, quoting, and formula-escaping failures in `laravel-rust-csv`.

## Error reference (`CsvError` and `ConfigError`)

| Symptom / Error | Cause | Fix |
| --- | --- | --- |
| `CsvError::LimitExceeded { kind: LimitKind::InputBytes, .. }` | Uploaded file or input exceeds `Limits::max_input_bytes` (default 10 MiB for `CsvUpload`, 64 MiB for `Reader`). | Raise `CSV_MAX_UPLOAD_BYTES` or `.limits(Limits::strict().with_max_input_bytes(...))` if larger files are legitimate, or return HTTP 413 to the client. |
| `CsvError::LimitExceeded { kind: LimitKind::FieldBytes \| RecordBytes \| FieldsPerRecord \| Records, .. }` | A single field, logical row, column count, or total record count exceeded `Limits`. | Reject untrusted uploads with HTTP 413, or raise the specific limit for trusted imports. |
| `CsvError::LimitExceeded { kind: LimitKind::SortRecords, .. }` | `Statement::order_by*` buffered more rows than `Limits::max_sort_records`. | Filter earlier with `Statement::and_where`, sort in the database before exporting, or raise `with_max_sort_records`. |
| `CsvError::LimitExceeded { kind: LimitKind::RegexSizeBytes, .. }` | A `Comparison::Regexp` pattern exceeded `Limits::max_regex_size_bytes`. | Simplify the pattern or avoid accepting unbounded user-supplied regexes. |
| `CsvError::SyntaxError { offset: Some(n) }` | `header_offset(Some(n))` points past EOF or to an empty record. | Verify the file is non-empty and `header_offset` matches the actual header line. |
| `CsvError::SyntaxError { offset: None }` | The header record contains duplicate column names. | Deduplicate headers before calling `header_offset`, or iterate without a header (`header_offset(None)`) and map positional columns. |
| `CsvError::InvalidArgument(_)` | Multi-byte delimiter/enclosure, identical control bytes, `Quoting::EscapeOnly` with `escape(None)`, `Quoting::NonNumeric` with `.` delimiter/enclosure, `flush_threshold(Some(0))`, or invalid download filename (`/` or `\`) or CR/LF `Content-Type`. | Pass valid single-byte distinct controls, sanitize filenames to basenames without path separators, and ensure `Content-Type` has no CR/LF. |
| `CsvError::CannotInsertRecord { validator }` | A registered validator (such as `ColumnConsistency`) rejected a row. | Inspect the row's column count or validator predicate before calling `insert_one`. |
| `CsvError::Encoding` | Unknown charset label or malformed byte sequence during `CharsetConverter` or `CsvUpload::input_encoding`. | Pass a supported encoding name (`UTF-8`, `UTF-16LE`, `UTF-16BE`, `UTF-32LE`, `UTF-32BE`, `ISO-8859-1`, `Windows-1252`) and verify the file matches it. |
| `CsvError::Io(_)` on `CsvUpload::open` | On Unix, the path is a symlink (`O_NOFOLLOW`), directory, FIFO, or unreadable file. | Always pass a framework-managed `laravel::http::UploadedFile` directly rather than constructing paths from user input. |
| `CsvError::Deserialize { offset }` | `serde::Deserialize` failed on record at original file offset `offset`. | Check field types (e.g., empty string in an integer column -> use `Option<i64>` or a custom deserializer) and header spelling. |
| `CsvError::Markup` | `HtmlConverter` or `XmlConverter` received an invalid XML/HTML element or attribute name or whitespace inside `id`. | Use valid XML Name tokens (letters, `_`, `:`, digits after the first character) and no whitespace in `table(..., id)`. |
| `ConfigError` at application boot | A `CSV_*` environment variable is malformed, `delimiter == enclosure`, or a limit is set to `0`. | Check `CSV_*` values in `.env` against [Laravel integration](laravel-integration.md#configuration-csvconfig). |

## Frequently asked questions

### Why did `"trailing\",next` parse as one field instead of two?

`CsvControl::default()` sets `escape` to `Some(b'\\')` to match PHP `league/csv` 9.31.1. In that mode, `\"` escapes the closing quote. Call `.escape(None)` on `Reader` or `Writer` for strict RFC 4180 parsing where quotes are escaped only as `""` and backslashes are literal.

### Why are spaces quoted in `Quoting::Minimal`?

PHP's `fputcsv` quotes fields containing spaces in `Quoting::Minimal`, and `laravel-rust-csv-core` preserves that output for byte-for-byte parity with `league/csv`. If you want every field quoted, use `Quoting::All`; if you want unquoted numeric cells, use `Quoting::NonNumeric`.

### Why is a leading `'` added to values in `CsvDownload`?

`CsvDownload` and `CsvStreamBuilder` enable `EscapeFormula::strict()` by default (`CSV_ESCAPE_FORMULAS=true`) to neutralize spreadsheet formulas (`=`, `+`, `-`, `@`, `\t`, `\r`, and leading-whitespace variants). Cells that already start with `'` are doubled (`''`) so `EscapeFormula::unescape_record` can recover the exact original text. Set `.escape_formulas(false)` only when exporting to non-spreadsheet consumers.

### Why did a UTF-8 file exported for Excel display accented characters incorrectly?

Excel on Windows defaults to the local legacy codepage unless a UTF-8 BOM is present. Add `.output_bom(Some(Bom::Utf8))` on `Writer`, `CsvDownload`, or `CsvStreamBuilder`, or set `CSV_OUTPUT_BOM=UTF-8`.
