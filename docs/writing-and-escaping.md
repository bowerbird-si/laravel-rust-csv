# Writing and escaping

Write RFC 4180 CSV streams with configurable quoting modes, column consistency validators, spreadsheet formula-injection escaping, in-memory buffers, and HTML, JSON, and XML converters.

## Streaming CSV writer

`Writer<W: Write>` writes records directly to any `std::io::Write` sink (such as a `Vec<u8>`, file, or buffered stream):

```rust
use laravel_rust_csv::{Bom, ColumnConsistency, EscapeFormula, Quoting, Result, Writer};

fn write_report() -> Result<String> {
    let guard = EscapeFormula::strict();
    let mut writer = Writer::new(Vec::new())
        .escape(None)?
        .end_of_line("\r\n")
        .quoting(Quoting::Minimal)?
        .output_bom(Some(Bom::Utf8))?
        .column_consistency(ColumnConsistency::auto())
        .formula_escaper(guard);

    writer.insert_one([Some("name".to_owned()), Some("note".to_owned())])?;
    writer.insert_one([Some("Alice".to_owned()), Some("=SUM(A1:A2)".to_owned())])?;
    Ok(String::from_utf8_lossy(&writer.into_inner()?).into_owned())
}
```

### Quoting modes (`Quoting`)

| Mode | Behaviour | Validation |
| --- | --- | --- |
| `Quoting::Minimal` | Default. Matches PHP `fputcsv`: quotes fields containing the delimiter, enclosure, escape, `\n`, `\r`, `\t`, or space. | Always valid |
| `Quoting::All` | Encloses every field and doubles internal enclosure bytes. | Always valid |
| `Quoting::None` | Joins raw fields with the delimiter without quoting. | Always valid |
| `Quoting::NonNumeric` | Leaves plain numeric values unquoted; quotes non-numeric values and numbers containing `\0`, `\t`, `\n`, `\r`, `\x0B`, or `\x0C`. | Rejects `.` as delimiter or enclosure (`CsvError::InvalidArgument`) |
| `Quoting::EscapeOnly` | Escapes delimiter, escape, `\r`, and `\n` using the escape byte instead of quoting. | Rejects `escape(None)` (`CsvError::InvalidArgument`) |

### Formatters and validators

- Formatters run in registration order before validators.
- Validators run before bytes are written; any failing validator returns `CsvError::CannotInsertRecord { validator }`.
- `ColumnConsistency::auto()` locks the column count on the first inserted record; `ColumnConsistency::fixed(n)` enforces exactly `n` columns from the first record.
- `flush_threshold(Some(n))` flushes the underlying writer every `n` records (rejects `Some(0)` with `CsvError::InvalidArgument`).

## Formula-injection escaping (`EscapeFormula`)

Spreadsheet tools (Excel, LibreOffice Calc, Google Sheets) can execute cell values beginning with `=`, `+`, `-`, `@`, `\t`, or `\r` as formulas when a user opens a CSV file.

- **`EscapeFormula::new()`** matches `league/csv` 9.31.1:
  - Triggers on `=`, `-`, `+`, `@`, `\t`, `\r` and on cells already starting with the escape character (`'` by default).
  - Doubling a leading escape character makes `escape_record` and `unescape_record` lossless (`"'hello"` -> `"''hello"` -> `"'hello"`).
  - Custom prefixes and extra single-byte triggers are supported via `with_escape` and `with_special_chars`.
- **`EscapeFormula::strict()`** extends the default check for untrusted web exports:
  - Also escapes cells where a formula trigger appears after leading ASCII whitespace (` `, `\t`, `\r`, `\n`, `\x0B`, `\x0C`), such as `" =SUM(A1)"` or `"\n+1+1"`.
  - `Writer::formula_escaper` applies strict escaping after application formatters and neutralizes first-record `sep=` directives. Use the [protected dialect](security.md#spreadsheet-formula-injection-defense).

## In-memory `Buffer`

`Buffer` holds an editable in-memory table with an optional header, validators, and formatters (`insert`, `update`, `delete`, `truncate`, `records`, `len`, `is_empty`), enforcing `Limits` on stored rows.

## Converters and download headers

- **`JsonConverter`:** encodes a `Reader` into `JsonFormat::Standard` (JSON array), `NdJson`, `NdJsonHeader`, or `NdJsonHeaderLess`, with optional `with_pretty_print(indent)` and row formatters. Use `save(&reader, path)` to write the bounded result to a file.
- **`HtmlConverter`:** builds an HTML `<table>` with configurable `table` class/id, `thead`/`tfoot`, `tr` offset attribute, and `td` column attribute. Escapes HTML special characters and rejects invalid attribute names or whitespace in `id` (`CsvError::Markup`).
- **`XmlConverter`:** builds an XML tree with configurable root, record, and field elements plus offset/column attributes. Escapes XML entities, validates XML names, and exposes `XmlConverter::supports_header`.
- **`HttpHeaders::for_file_download(filename, content_type)`:** rejects CR/LF in `content_type` and `/`, `\`, or control bytes in `filename`, and returns RFC 6266 `Content-Disposition` (with ASCII fallback and `filename*=UTF-8''...` when non-ASCII or `%`), `Content-Type`, `Content-Transfer-Encoding: binary`, and `Content-Description: File Transfer`.
