//! Read an inventory file, prepare a download, and configure multipart imports.

use laravel_rust_csv::{Comparison, CsvDownload, CsvUpload, Limits, Reader, Result, Statement, Value};

fn main() -> Result<()> {
    let csv = Reader::from_str("item,count\nmarker,2\nfolder,5\n")
        .escape(None)
        .header_offset(Some(0))?;
    let matches = Statement::new()
        .and_where("count", Value::Int(3), Comparison::GreaterThan)
        .process(&csv)?;
    assert_eq!(matches.records()[0].get_by_name("item"), Some("folder"));

    let download = CsvDownload::new("inventory.csv")?
        .header(["item", "count"])
        .record([" =SUM(A1)", "5"])
        .build()?;
    assert!(download.status().is_success());

    // In a multipart handler, call uploads.open(&file) with a Laravel UploadedFile.
    let _uploads = CsvUpload::new()
        .limits(Limits::strict().with_max_records(10_000))
        .header_offset(Some(0));
    Ok(())
}
