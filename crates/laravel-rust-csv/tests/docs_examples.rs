//! Compile and behaviour checks for documentation snippets.

use laravel::Application;
use laravel::http::{IntoResponse, StatusCode, UploadedFile};
use laravel::validation::Valid;
use laravel_rust_csv::{
    Bom, ColumnConsistency, ColumnRef, Comparison, CsvControl, CsvDownload, CsvError, CsvServiceProvider,
    CsvStreamBuilder, CsvUpload, EscapeFormula, HtmlConverter, JsonConverter, JsonFormat, LimitKind, Limits,
    Quoting, Reader, Result, Statement, Value, Writer, XmlConverter,
};
use serde::Deserialize;

#[test]
fn docs_reading_and_querying_examples() -> Result<()> {
    let input = "name;city\nAlice;Brussels\nBob;Ghent\n";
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
    assert_eq!(names, vec!["Alice", "Bob"]);

    let staff = "id,dept,name,active\n1,eng,Bob,1\n2,sales,Carol,1\n3,eng,Alice,1\n";
    let reader = Reader::from_str(staff).escape(None).header_offset(Some(0))?;
    let result = Statement::new()
        .and_where("dept", Value::from("eng"), Comparison::Equals)
        .and_where("active", Value::from("1"), Comparison::Equals)
        .order_by_asc("name")
        .offset(0)?
        .limit(25)?
        .select(&[ColumnRef::from("name"), ColumnRef::from("id")])
        .process(&reader)?;
    let matched: Vec<String> = result
        .records()
        .iter()
        .filter_map(|row| row.get_by_name("name").map(str::to_owned))
        .collect();
    assert_eq!(matched, vec!["Alice", "Bob"]);
    Ok(())
}

#[test]
fn docs_writing_and_converters_examples() -> Result<()> {
    let guard = EscapeFormula::strict();
    let mut writer = Writer::new(Vec::new())
        .escape(None)?
        .end_of_line("\r\n")
        .quoting(Quoting::Minimal)?
        .output_bom(Some(Bom::Utf8))?
        .column_consistency(ColumnConsistency::auto())
        .add_formatter(move |row| guard.escape_record(row));

    writer.insert_one([Some("name".to_owned()), Some("note".to_owned())])?;
    writer.insert_one([Some("Alice".to_owned()), Some("=SUM(A1:A2)".to_owned())])?;
    let out = String::from_utf8_lossy(&writer.into_inner()?).into_owned();
    assert!(out.starts_with('\u{feff}'));
    assert!(out.contains("Alice,'=SUM(A1:A2)\r\n"));

    let reader = Reader::from_str("id,name\n1,<Alice & Bob>\n")
        .escape(None)
        .header_offset(Some(0))?;
    let ndjson = JsonConverter::new().format(JsonFormat::NdJson).encode(&reader)?;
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
    assert!(ndjson.contains("\"id\":\"1\""));
    assert!(html.contains("&lt;Alice &amp; Bob&gt;"));
    assert!(xml.contains("&lt;Alice &amp; Bob&gt;"));
    Ok(())
}

#[test]
fn docs_migration_and_provider_examples() -> Result<()> {
    let csv = "id,name,status\n1,Bob,active\n2,Alice,active\n3,Carol,disabled\n";
    let reader = Reader::from_str(csv).escape(None).header_offset(Some(0))?;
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
    let exported = String::from_utf8_lossy(&writer.into_inner()?).into_owned();
    assert_eq!(exported, "2,Alice,active\n1,Bob,active\n");

    let _builder = Application::configure().with_providers(|providers| {
        providers.add(CsvServiceProvider::new());
    });
    Ok(())
}

#[tokio::test]
async fn docs_cookbook_download_and_stream_compile() -> Result<()> {
    let raw_csv = "order_id,customer,total,status\n102,Bob,25,paid\n101,=Alice,10,paid\n";
    let reader = Reader::from_str(raw_csv).escape(None).header_offset(Some(0))?;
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
    let response = download.into_response();
    assert_eq!(response.status(), StatusCode::OK);

    let mut columns = ColumnConsistency::fixed(3);
    let stream = CsvStreamBuilder::new("audit-log.csv")?
        .chunk_bytes(16 * 1024)
        .add_validator("columns", move |row| columns.validate(row))
        .stream(|mut writer| async move {
            writer.write_record(["timestamp", "actor", "event"]).await?;
            writer
                .write_record(["2026-12-15T00:00:00Z", "alice", "login"])
                .await?;
            writer.finish().await
        });
    assert_eq!(stream.into_response().status(), StatusCode::OK);
    Ok(())
}

#[laravel::input]
#[validate(anyone)]
struct ImportRequest {
    #[validate(required)]
    file: UploadedFile,
}

#[derive(Debug, Deserialize)]
struct ProductRow {
    #[allow(dead_code)]
    sku: String,
    #[allow(dead_code)]
    name: String,
}

#[allow(dead_code)]
async fn import_contacts(Valid(input): Valid<ImportRequest>) -> (StatusCode, String) {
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
                kind:
                    LimitKind::Records
                    | LimitKind::RecordBytes
                    | LimitKind::FieldBytes
                    | LimitKind::FieldsPerRecord,
                ..
            }) => {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "CSV row exceeded upload limits.".to_owned(),
                );
            }
            Err(_) => {
                return (StatusCode::UNPROCESSABLE_ENTITY, "CSV parsing failed.".to_owned());
            }
        }
    }
    (StatusCode::OK, format!("Imported {imported} rows."))
}

#[allow(dead_code)]
fn load_legacy_catalog(file: &UploadedFile) -> Result<Vec<ProductRow>> {
    let reader = CsvUpload::new()
        .input_encoding("ISO-8859-1")
        .header_offset(Some(0))
        .open(file)?;
    reader.deserialize_records::<ProductRow>()?.collect()
}
