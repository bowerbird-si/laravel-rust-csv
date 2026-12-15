# Getting started

Install `laravel-rust-csv`, parse and query a CSV document, build a formula-safe download, and register the Laravel service provider in five minutes.

## Prerequisites

- Rust 1.99 or newer (edition 2024).
- `laravel-rust` 0.3 when using the Laravel adapter (`laravel-rust-csv-core` has no framework dependency).

## Installation

Add the Laravel adapter from Git while the crate is in pre-release:

```shellscript
cargo add --git https://github.com/bowerbird-si/laravel-rust-csv laravel-rust-csv
```

Or add it to `Cargo.toml`:

```toml
[dependencies]
laravel-rust-csv = { git = "https://github.com/bowerbird-si/laravel-rust-csv" }
```

To use the framework-free core crate alone in a CLI or worker, depend on `laravel-rust-csv-core` from the same repository.

## Minimal runnable example

This example is [`crates/laravel-rust-csv/examples/quickstart.rs`](../crates/laravel-rust-csv/examples/quickstart.rs) and is compiled in CI:

```rust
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
```

Run it from a checkout with:

```shellscript
cargo run --example quickstart
```

## Register the Laravel service provider

To share `CSV_*` environment settings across routes through `CsvService`, add `CsvServiceProvider` when configuring your application:

```rust
use laravel::Application;
use laravel_rust_csv::CsvServiceProvider;

pub fn configure() -> laravel::ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(CsvServiceProvider::new());
    })
}
```

At boot, `CsvServiceProvider` validates `CsvConfig` (rejecting conflicting control characters, unknown BOM names, or zero limits) and registers a `CsvService` singleton.

## Next

- Learn parsing, headers, queries, and charsets in [Reading and querying](reading-and-querying.md).
- Configure downloads, chunked streams, and uploads in [Laravel integration](laravel-integration.md).
- Review security controls in [Security](security.md).
