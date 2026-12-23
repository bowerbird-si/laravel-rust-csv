# laravel-rust-csv

Rust port of [`league/csv`](https://github.com/thephpleague/csv) 9.31.1 for Laravel for Rust: RFC 4180 streaming CSV reading and writing, Statement queries, BOM and charset handling, and formula-injection escaping.

The workspace ships two MIT-licensed crates:

- `laravel-rust-csv-core`: framework-free CSV parser, writer, `Statement` query engine, `Bom`, `CharsetConverter`, `EscapeFormula`, `FragmentFinder`, `Buffer`, and HTML/JSON/XML converters.
- `laravel-rust-csv`: Laravel for Rust 0.5 adapter adding `CsvConfig`, `CsvServiceProvider`, `CsvDownload`, chunked `CsvStreamBuilder` / `CsvStream`, and bounded `CsvUpload` for `UploadedFile` inputs.

## Reading order

| If you want to... | Read |
| --- | --- |
| Install the crate and run a working example | [Getting started](getting-started.md) |
| Parse CSV streams, map headers, run `Statement` queries, and handle BOMs or charsets | [Reading and querying](reading-and-querying.md) |
| Write CSV output, choose quoting modes, escape formulas, and convert to HTML, JSON, or XML | [Writing and escaping](writing-and-escaping.md) |
| Configure `CSV_*` environment variables, return downloads or streams, and parse uploads in Laravel | [Laravel integration](laravel-integration.md) |
| Copy complete task-oriented handlers and import pipelines | [Cookbook](cookbook.md) |
| Port existing `league/csv` PHP code and review intentional differences | [Migrating from PHP](migrating-from-php.md) |
| Diagnose `CsvError`, `LimitKind`, encoding, and header errors | [Troubleshooting](troubleshooting.md) |
| Review trust boundaries, formula-injection defenses, and upload resource limits | [Security](security.md) |

Community package, not affiliated with Laravel.
