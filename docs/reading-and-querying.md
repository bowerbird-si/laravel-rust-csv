# Reading and querying

Parse RFC 4180 CSV streams, map header rows, run `Statement` queries with 16 comparison operators, detect delimiters, and transcode BOMs and legacy charsets.

## Opening a CSV document

`Reader` accepts strings, byte slices, buffered streams (`BufRead`), and file paths:

```rust
use laravel_rust_csv::{CsvControl, Limits, Reader, Result};

fn read_semicolon_csv(input: &str) -> Result<Vec<String>> {
    let reader = Reader::from_str(input)
        .control(CsvControl::default().delimiter(b";")?.escape(None))
        .limits(Limits::strict())
        .header_offset(Some(0))?;

    let mut names = Vec::new();
    for record in reader.records()? {
        let record = record?;
        if let Some(name) = record.get_by_name("name") {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}
```

- **Streaming vs replayable sources:** `Reader::from_str`, `Reader::from_bytes`, and `Reader::from_path` can be iterated multiple times. `Reader::from_reader` reads any `BufRead` source in a single streaming pass without buffering the full file.
- **RFC 4180 vs PHP backslash escape:** `CsvControl::default()` uses `,` delimiter, `"` enclosure, and `Some(b'\\')` escape to match `league/csv` 9.31.1. Pass `.escape(None)` for strict RFC 4180 doubled-quote escaping (`""`) where backslashes are literal.
- **Empty records:** empty lines are skipped by default (preserving original zero-based file record offsets). Call `.include_empty_records()` to emit empty rows as zero-field records.

## Headers and record mapping

Call `.header_offset(Some(0))` to treat record `0` as the header row:

- Non-zero offsets (for example `.header_offset(Some(1))`) skip only the header record itself and still yield records before and after it, matching `league/csv`.
- Short rows are padded with `None` for missing header columns; extra columns beyond the header are truncated when mapped.
- Duplicate header column names or a missing/empty header offset return `CsvError::SyntaxError`.
- Override the file's header on a single pass with `reader.records_with_header(&["id", "name"])` or `reader.map_header(&["id", "name"])`.
- Deserialize records into strongly-typed structs with `serde::Deserialize` using `reader.deserialize_records::<MyRow>()`, which surfaces decode errors as `CsvError::Deserialize { offset }`.

## Accessors and transforms

`Reader` and `ResultSet` expose direct accessors matching `league/csv`:

- `first()`, `last()`, `nth(n)`, `value(ColumnRef)` (supports negative column indexes via `ColumnRef::Index(-1)`), `count()`.
- `fetch_column(col)` and `fetch_pairs(key_col, value_col)`.
- `chunk_by(size)`, `slice(offset, limit)`, `select(cols)`, `select_all_except(cols)`, `filter(pred)`, `sorted(cmp)`, `each`, `exists`, `reduce`, and `map`.

## Statement queries

`Statement` builds immutable query pipelines that evaluate in `league/csv` order: `where` predicates -> `order_by` sorting -> `offset` and `limit` -> column `select` / `select_all_except`.

```rust
use laravel_rust_csv::{ColumnRef, Comparison, Reader, Result, Statement, Value};

fn query_active_engineers(input: &str) -> Result<Vec<String>> {
    let reader = Reader::from_str(input)
        .escape(None)
        .header_offset(Some(0))?;

    let result = Statement::new()
        .and_where("dept", Value::from("eng"), Comparison::Equals)
        .and_where("active", Value::from("1"), Comparison::Equals)
        .order_by_asc("name")
        .offset(0)?
        .limit(25)?
        .select(&[ColumnRef::from("name"), ColumnRef::from("id")])
        .process(&reader)?;

    Ok(result
        .records()
        .iter()
        .filter_map(|row| row.get_by_name("name").map(str::to_owned))
        .collect())
}
```

### Supported `Comparison` operators

`Comparison::try_from_operator` and `Comparison::from_operator` accept all 16 `league/csv` operators and their aliases:

| Variant | Primary token | Aliases |
| --- | --- | --- |
| `Equals` | `=` | `EQ`, `IS`, `EQUAL`, `EQUALS` |
| `NotEquals` | `!=` | `<>`, `NEQ`, `IS NOT`, `NOT EQUAL` |
| `GreaterThan` | `>` | `GT`, `GREATER THAN` |
| `GreaterThanOrEqual` | `>=` | `GTE`, `GREATER THAN OR EQUAL` |
| `LesserThan` | `<` | `LT`, `LESSER THAN` |
| `LesserThanOrEqual` | `<=` | `LTE`, `LESSER THAN OR EQUAL` |
| `Between` / `NotBetween` | `BETWEEN` / `NBETWEEN` | `NOT_BETWEEN`, `NOT BETWEEN` |
| `In` / `NotIn` | `IN` / `NIN` | `NOT_IN`, `NOT IN` |
| `Regexp` / `NotRegexp` | `REGEXP` / `NREGEXP` | `NOT_REGEXP`, `NOT REGEXP` |
| `Contains` / `NotContain` | `CONTAINS` / `NCONTAIN` | `NOT_CONTAIN`, `NOT CONTAIN`, `DOES_NOT_CONTAIN`, `DOES NOT CONTAIN` |
| `StartsWith` | `STARTS_WITH` | `STARTS WITH`, `START WITH` |
| `EndsWith` | `ENDS_WITH` | `ENDS WITH`, `END WITH` |

`Statement` also supports boolean combinators (`and_where`, `or_where`, `where_not`, `xor_where`), column-to-column predicates (`*_where_column`), offset predicates (`*_where_offset`), conditional clauses (`when`), and multi-column sorting (`order_by_asc`, `order_by_desc`, `order_by`, `order_by_comparator`). Regular expressions run on Rust's linear-time `regex` engine and obey `Limits::max_regex_size_bytes`. Sorting obeys `Limits::max_sort_records`.

## BOM, charset conversion, delimiter stats, and fragments

- **`Bom`:** `Bom::try_from_sequence` detects `Utf32Le`, `Utf32Be`, `Utf16Be`, `Utf16Le`, and `Utf8` (checking 4-byte `Utf32Le` before 2-byte `Utf16Le`). `Reader` strips the input BOM by default (even before a quoted first field) unless `.include_input_bom()` is set.
- **`CharsetConverter`:** transcodes byte streams or records between UTF-8, UTF-16LE/BE, UTF-32LE/BE, ISO-8859-1, Windows-1252, and other WHATWG encodings. `CharsetConverter::convert_skipping_bom` auto-detects and strips a leading BOM before decoding.
- **`Info::delimiter_stats`:** scores candidate delimiters over the first `limit` records using `league/csv` recursive field counting so callers can detect `,`, `;`, `\t`, or `|`.
- **`SwapDelimiter`:** translates multi-byte or alternate delimiters (such as `§`) into a single-byte CSV delimiter before parsing.
- **`FragmentFinder`:** selects RFC 7111 `row=`, `col=`, and `cell=` fragments via `find_all`, `find_first`, and `find_first_or_fail`. The corresponding reader methods are `matching`, `matching_first`, and `matching_first_or_fail` (returning `CsvError::FragmentNotFound` when unmatched).
