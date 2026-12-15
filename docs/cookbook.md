# Cookbook

End-to-end recipes for exporting query results, streaming large CSV downloads, importing bounded multipart uploads, transcoding legacy spreadsheets, and converting CSV to JSON, HTML, or XML.

## Export a filtered CSV download

**Goal:** Query records with `Statement` and return a formula-safe CSV download with an Excel UTF-8 BOM and RFC 6266 UTF-8 filename.

**Complete code:**

```rust
use laravel::http::IntoResponse;
use laravel_rust_csv::{Bom, ColumnRef, Comparison, CsvDownload, CsvError, Reader, Statement, Value};

pub async fn export_active_orders(raw_csv: &str) -> Result<impl IntoResponse, CsvError> {
    let reader = Reader::from_str(raw_csv)
        .escape(None)
        .header_offset(Some(0))?;

    let filtered = Statement::new()
        .and_where("status", Value::from("paid"), Comparison::Equals)
        .order_by_asc("order_id")
        .select(&[
            ColumnRef::from("order_id"),
            ColumnRef::from("customer"),
            ColumnRef::from("total"),
        ])
        .process(&reader)?;

    let mut download = CsvDownload::new("orders-été.csv")?
        .output_bom(Some(Bom::Utf8))
        .header(["order_id", "customer", "total"]);

    for row in filtered.records() {
        download = download.record([
            row.get_by_name("order_id").unwrap_or_default(),
            row.get_by_name("customer").unwrap_or_default(),
            row.get_by_name("total").unwrap_or_default(),
        ]);
    }

    Ok(download)
}
```

**How it works and pitfalls:** `CsvDownload::new` validates the filename before any row is encoded and emits both `filename="..."` and `filename*=UTF-8''...`. Formula escaping runs automatically after any custom formatters so user-supplied customer names beginning with `=`, `+`, `-`, `@`, or leading spaces are neutralized.

## Stream a large export without buffering in memory

**Goal:** Export tens of thousands of rows from a database cursor or async generator using bounded chunk memory.

**Complete code:**

```rust
use laravel::http::IntoResponse;
use laravel_rust_csv::{ColumnConsistency, CsvError, CsvStreamBuilder};

pub async fn stream_audit_log(rows: Vec<[String; 3]>) -> Result<impl IntoResponse, CsvError> {
    let mut columns = ColumnConsistency::fixed(3);
    let stream = CsvStreamBuilder::new("audit-log.csv")?
        .chunk_bytes(16 * 1024)
        .add_validator("columns", move |row| columns.validate(row))
        .stream(|mut writer| async move {
            writer.write_record(["timestamp", "actor", "event"]).await?;
            for row in rows {
                writer.write_record(row).await?;
            }
            writer.finish().await
        });

    Ok(stream)
}
```

**How it works and pitfalls:** Propagate errors from `write_record` and `finish` with `?`. If `ColumnConsistency` rejects a malformed row mid-stream, previously flushed records stay intact and Laravel closes the response as incomplete so the client detects truncation instead of saving a partial file as valid.

## Accept and validate a multipart CSV upload

**Goal:** Parse a user-uploaded CSV in a Laravel route handler while rejecting oversized files, overly wide rows, and invalid headers.

**Complete code:**

```rust
use laravel::http::{StatusCode, UploadedFile};
use laravel::validation::Valid;
use laravel_rust_csv::{CsvError, CsvUpload, LimitKind, Limits};

#[laravel::input]
#[validate(anyone)]
pub struct ImportRequest {
    #[validate(required)]
    pub file: UploadedFile,
}

pub async fn import_contacts(Valid(input): Valid<ImportRequest>) -> (StatusCode, String) {
    let uploader = CsvUpload::new()
        .limits(
            Limits::strict()
                .with_max_input_bytes(2 * 1024 * 1024)
                .with_max_records(10_000),
        )
        .header_offset(Some(0));

    let reader = match uploader.open(&input.file) {
        Ok(reader) => reader,
        Err(CsvError::LimitExceeded { kind, limit }) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("CSV upload exceeded {kind:?} limit ({limit})."),
            );
        }
        Err(_) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Uploaded CSV could not be opened.".to_owned(),
            );
        }
    };

    let records = match reader.records() {
        Ok(records) => records,
        Err(CsvError::SyntaxError { .. }) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                "CSV header row is missing or contains duplicate column names.".to_owned(),
            );
        }
        Err(_) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Uploaded CSV is invalid.".to_owned(),
            );
        }
    };

    let mut imported = 0usize;
    for row in records {
        match row {
            Ok(_) => imported += 1,
            Err(CsvError::LimitExceeded {
                kind: LimitKind::Records | LimitKind::RecordBytes | LimitKind::FieldBytes | LimitKind::FieldsPerRecord,
                ..
            }) => {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "CSV row exceeded upload limits.".to_owned(),
                );
            }
            Err(_) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "CSV parsing failed.".to_owned(),
                );
            }
        }
    }

    (StatusCode::OK, format!("Imported {imported} rows."))
}
```

**How it works and pitfalls:** Do not reflect raw cell contents back into HTTP error bodies or logs. Handle `CsvError::LimitExceeded` with `413 Payload Too Large` and `CsvError::SyntaxError` with `422 Unprocessable Entity`.

## Import legacy ISO-8859-1 or UTF-16 spreadsheets

**Goal:** Detect or transcode an Excel UTF-16LE or legacy ISO-8859-1 CSV upload into UTF-8 records before deserializing into a Rust struct.

**Complete code:**

```rust
use laravel::http::UploadedFile;
use laravel_rust_csv::{CsvUpload, Result};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct ProductRow {
    pub sku: String,
    pub name: String,
}

pub fn load_legacy_catalog(file: &UploadedFile) -> Result<Vec<ProductRow>> {
    let reader = CsvUpload::new()
        .input_encoding("ISO-8859-1")
        .header_offset(Some(0))
        .open(file)?;

    reader.deserialize_records::<ProductRow>()?.collect()
}
```

**How it works and pitfalls:** When `input_encoding` is set on `CsvUpload`, any recognized Unicode BOM (UTF-8, UTF-16LE/BE, UTF-32LE/BE) takes precedence over the declared encoding and is stripped automatically unless `.include_input_bom()` is set.

## Convert CSV to NDJSON, HTML, and XML

**Goal:** Transform a parsed CSV document into newline-delimited JSON for log pipelines, an HTML table for reports, or XML for external integrations.

**Complete code:**

```rust
use laravel_rust_csv::{HtmlConverter, JsonConverter, JsonFormat, Reader, Result, XmlConverter};

pub fn export_formats(input: &str) -> Result<(String, String, String)> {
    let reader = Reader::from_str(input)
        .escape(None)
        .header_offset(Some(0))?;

    let ndjson = JsonConverter::new()
        .format(JsonFormat::NdJson)
        .encode(&reader)?;

    let html = HtmlConverter::new()
        .table("data-table", "items")
        .tr("data-row")?
        .td("data-col")?
        .convert(&reader, &["id".to_owned(), "name".to_owned()], &[])?;

    let xml = XmlConverter::new()
        .root_element("items")?
        .record_element("item", "offset")?
        .field_element(Some("field"), "name")?
        .import(&reader)?;

    Ok((ndjson, html, xml))
}
```

**How it works and pitfalls:** Both `HtmlConverter` and `XmlConverter` escape cell values (`&`, `<`, `>`, `"`, `'`) and validate element and attribute names, returning `CsvError::Markup` if a caller supplies an invalid tag or attribute name.
