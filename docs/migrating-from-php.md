# Migrating from PHP

Side-by-side equivalents for `league/csv` 9.31.1 and every intentional difference between PHP and `laravel-rust-csv`.

## Side-by-side comparison

Reading, querying, and escaping formulas in PHP `league/csv` 9.31.1:

```php
use League\Csv\EscapeFormula;
use League\Csv\Reader;
use League\Csv\Statement;
use League\Csv\Writer;

$reader = Reader::fromString($csv);
$reader->setEscape('');
$reader->setHeaderOffset(0);

$records = (new Statement())
    ->andWhere('status', '=', 'active')
    ->orderByAsc('name')
    ->offset(0)
    ->limit(50)
    ->process($reader);

$writer = Writer::fromString();
$writer->setEscape('');
$writer->addFormatter((new EscapeFormula())->escapeRecord(...));
$writer->insertAll($records);
```

The equivalent in Rust with `laravel-rust-csv`:

```rust
use laravel_rust_csv::{Comparison, EscapeFormula, Reader, Result, Statement, Value, Writer};

fn filter_and_export(csv: &str) -> Result<String> {
    let reader = Reader::from_str(csv)
        .escape(None)
        .header_offset(Some(0))?;

    let records = Statement::new()
        .and_where("status", Value::from("active"), Comparison::Equals)
        .order_by_asc("name")
        .offset(0)?
        .limit(50)?
        .process(&reader)?;

    let guard = EscapeFormula::new();
    let mut writer = Writer::new(Vec::new())
        .escape(None)?
        .add_formatter(move |row| guard.escape_record(row));

    for row in records.records() {
        writer.insert_one(row.as_slice())?;
    }

    Ok(String::from_utf8_lossy(&writer.into_inner()?).into_owned())
}
```

## API mapping

| PHP (`league/csv` 9.31.1) | Rust (`laravel-rust-csv`) |
| --- | --- |
| `Reader::fromString($s)` / `fromPath($p)` / `fromStream($r)` | `Reader::from_str(s)` / `Reader::from_path(p)` / `Reader::from_reader(r)` |
| `setDelimiter` / `setEnclosure` / `setEscape('')` | `.delimiter(b";")` / `.enclosure(b"'")` / `.escape(None)` |
| `setHeaderOffset(0)` / `getHeader()` | `.header_offset(Some(0))?` / `reader.header()?` |
| `skipEmptyRecords()` / `includeEmptyRecords()` | `.skip_empty_records()` / `.include_empty_records()` |
| `Statement::andWhere / orWhere / whereNot / xorWhere` | `Statement::and_where / or_where / where_not / xor_where` |
| `Statement::orderByAsc / orderByDesc / offset / limit / select` | `Statement::order_by_asc / order_by_desc / offset / limit / select` |
| `Writer::fromString()` / `insertOne` / `insertAll` | `Writer::new(Vec::new())` / `insert_one` / `insert_all` |
| `Writer::setQuoting(Quoting::Minimal\|All\|None\|NonNumeric\|EscapeOnly)` | `Writer::quoting(Quoting::Minimal\|All\|None\|NonNumeric\|EscapeOnly)` |
| `ColumnConsistency` | `ColumnConsistency::auto()` / `ColumnConsistency::fixed(n)` |
| `EscapeFormula::escapeRecord` / `unescapeRecord` | `EscapeFormula::new().escape_record` / `unescape_record` (plus `EscapeFormula::strict()`) |
| `Bom::tryFromSequence` / `tryFromEncoding` | `Bom::try_from_sequence` / `Bom::try_from_encoding` |
| `Info::getDelimiterStats` | `Info::delimiter_stats` |
| `CharsetConverter` | `CharsetConverter` / `CsvUpload::input_encoding` |
| `SwapDelimiter` | `SwapDelimiter` |
| `FragmentFinder` / `Reader::matching*` | `FragmentFinder` / `Reader::matching*` |
| `HTMLConverter` / `JsonConverter` / `XMLConverter` | `HtmlConverter` / `JsonConverter` / `XmlConverter` |
| `Buffer` | `Buffer` |
| `AbstractCsv::download()` / `HttpHeaders::forFileDownload()` | `CsvDownload` / `CsvStreamBuilder` / `HttpHeaders::for_file_download` |

## Deliberate differences from PHP

Every `diverged` row in [`parity.toml`](../parity.toml) is listed below along with what to do in Rust:

1. **Bounded resource limits by default (`reader.limits`):** `Reader` applies bounded defaults (`Limits::default()`), and `CsvUpload` applies tighter upload bounds (`Limits::strict()`). PHP `league/csv` reads unbounded lines and files by default. For trusted local batch jobs, opt in explicitly with `.limits(Limits::unlimited())`.
2. **Strict formula escaping and safe Laravel download defaults (`escape_formula.strict`):** `EscapeFormula::new()` matches PHP `league/csv` 9.31.1 byte-for-byte. `EscapeFormula::strict()` additionally escapes cells where a formula trigger appears after leading ASCII whitespace (` `, `\t`, `\r`, `\n`, `\x0B`, `\x0C`), and `CsvDownload` / `CsvStreamBuilder` enable strict escaping by default (`CSV_ESCAPE_FORMULAS=true`). Pass `.escape_formulas(false)` or `.formula_escaper(EscapeFormula::new())` if you need raw or PHP-exact output.
3. **Composable Rust adapters instead of PHP stream filters (`stream.php_filters`):** PHP's `StreamFilter`, `CallbackStreamFilter`, `EncloseField`, and `RFC4180Field` (`php_user_filter`) do not exist in Rust. Use `Quoting`, `CharsetConverter`, `SwapDelimiter`, and `std::io::Read`/`Write` wrappers instead.
4. **Typed `serde` deserialization instead of PHP reflection (`serializer.denormalizer`):** Rather than PHP's `Serializer\Denormalizer`, `#[MapCell]`, `#[MapRecord]`, `TypeFormatter`, and `EnumFormatter`, derive `serde::Deserialize` on your row struct and call `reader.deserialize_records::<T>()`.
5. **Static types instead of runtime heuristic schema inference (`schema.inference`):** PHP's `Schema\Inspector` and `Schema\*Field` infer dynamic PHP types by sampling rows. In Rust, define a typed struct with `serde::Deserialize` or parse specific columns explicitly.
6. **Native iterators instead of PHP database result handles (`rdbms.result`):** `RdbmsResult` wraps PHP PDO, mysqli, PgSql, and SQLite3 handles. In Laravel for Rust, iterate query results directly and pass rows into `Writer`, `CsvDownload`, or `CsvStreamBuilder`.

## Migration traps

- **Escape character default:** Like `league/csv` 9.31.1, `CsvControl::default()` sets `escape` to `Some(b'\\')` for PHP `fgetcsv` parity, while `CsvConfig`, `CsvDownload`, `CsvStreamBuilder`, and `CsvUpload` default to RFC 4180 (`escape: None`). When parsing RFC 4180 files with `Reader::from_str`, call `.escape(None)`.
- **Formatter ordering with `EscapeFormula`:** If you register both a trimming formatter and `EscapeFormula` on core `Writer`, add `EscapeFormula` last. `CsvDownload` and `CsvStreamBuilder` enforce this ordering automatically.
- **Single-pass `BufRead` sources:** `Reader::from_reader` consumes the underlying stream in one pass; `Statement` sorting or multiple iterations require a replayable source (`Reader::from_str`, `Reader::from_bytes`, `Reader::from_path`) or collecting records into `Buffer`.
