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
| `Statement::orderBy(callable) / orderByAsc / orderByDesc / offset / limit / select` | `Statement::order_by_comparator / order_by_asc / order_by_desc / offset / limit / select` |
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

1. **Bounded resource limits (`reader.limits`)**. `Reader` uses `Limits::default()`, and `CsvUpload` uses `Limits::strict()`. Configure separate caps for input bytes, materialized rows and keys, and buffered conversion output. Trusted local jobs can opt in to `.limits(Limits::unlimited())`.
2. **Strict formula escaping (`escape_formula.strict`)**. `EscapeFormula::new()` follows the PHP defaults. Strict mode adds full-width triggers and checks after leading BOMs and ASCII whitespace. Laravel CSV downloads and streams apply strict escaping after other formatters, block first-record `sep=` directives, and enforce the [protected HTTP dialect](security.md#spreadsheet-formula-injection-defense). For PHP-exact escaping on a non-spreadsheet export, disable the default with `.escape_formulas(false)` and add a formatter using `EscapeFormula::new()`.
3. **Composable Rust adapters instead of PHP stream filters (`stream.php_filters`):** PHP's `StreamFilter`, `CallbackStreamFilter`, `EncloseField`, and `RFC4180Field` (`php_user_filter`) do not exist in Rust. Use `Quoting`, `CharsetConverter`, `SwapDelimiter`, and `std::io::Read`/`Write` wrappers instead.
4. **Typed `serde` deserialization instead of PHP reflection (`serializer.denormalizer`):** Rather than PHP's `Serializer\Denormalizer`, `#[MapCell]`, `#[MapRecord]`, `TypeFormatter`, and `EnumFormatter`, derive `serde::Deserialize` on your row struct and call `reader.deserialize_records::<T>()`.
5. **Static types instead of runtime heuristic schema inference (`schema.inference`):** PHP's `Schema\Inspector` and `Schema\*Field` infer dynamic PHP types by sampling rows. In Rust, define a typed struct with `serde::Deserialize` or parse specific columns explicitly.
6. **Native iterators instead of PHP database result handles (`rdbms.result`):** `RdbmsResult` wraps PHP PDO, mysqli, PgSql, and SQLite3 handles. In Laravel for Rust, iterate query results directly and pass rows into `Writer`, `CsvDownload`, or `CsvStreamBuilder`.

7. **Regular expression syntax (`statement.regexp_engine`)**. `Regexp` and `NotRegexp` use Rust's size-bounded `regex` engine. Rewrite PCRE patterns that use look-around or backreferences. These constructs return `CsvError::Query`. [Rust regex syntax](https://docs.rs/regex/latest/regex/#syntax)
8. **Column-transform sorting (`statement.order_by_transform`)**. `Statement::order_by_asc` and `Statement::order_by_desc` sort directly on a column; pass a custom comparator to `Statement::order_by_comparator` for transformed sort keys.
9. **Path-based JSON saving (`converter.json_stream_save`)**. `JsonConverter::save` accepts a filesystem path and encodes within `Limits::max_output_bytes` before writing, rather than streaming incrementally into an open PHP stream resource.
10. **JSON and XML downloads (`converter.http_download`)**. Encode with `JsonConverter::encode` or `XmlConverter::import`, then return the converted body and headers from `HttpHeaders::for_file_download` through a Laravel HTTP response. PHP's download methods write to `php://output`.

## Migration traps

- **Escape character default:** Like `league/csv` 9.31.1, `CsvControl::default()` sets `escape` to `Some(b'\\')` for PHP `fgetcsv` parity, while `CsvConfig`, `CsvDownload`, `CsvStreamBuilder`, and `CsvUpload` default to RFC 4180 (`escape: None`). When parsing RFC 4180 files with `Reader::from_str`, call `.escape(None)`.
- **Formatter ordering with `EscapeFormula`:** Use `Writer::formula_escaper` to apply formula escaping after all application formatters. `CsvDownload` and `CsvStreamBuilder` enforce this ordering automatically.
- **Single-pass `BufRead` sources:** `Reader::from_reader` consumes the underlying stream in one pass. `Statement` can sort rows buffered during that pass, subject to the sort and materialization limits. For a second scan or delimiter statistics, use a replayable source such as `Reader::from_str`, `Reader::from_bytes`, or `Reader::from_path`.
