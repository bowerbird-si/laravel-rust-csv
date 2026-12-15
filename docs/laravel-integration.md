# Laravel integration

Register `CsvServiceProvider`, configure `CSV_*` environment variables, return buffered or chunked CSV downloads, and parse multipart `UploadedFile` inputs safely.

## Service provider and `CsvService`

Register `CsvServiceProvider` on your `laravel::Application`:

```rust
use laravel::Application;
use laravel_rust_csv::CsvServiceProvider;

pub fn app_builder() -> laravel::ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(CsvServiceProvider::new());
    })
}
```

At boot, the provider loads `CsvConfig`, calls `CsvConfig::validate()`, and registers a `CsvService` singleton. Inject or resolve `CsvService` to create `CsvDownload`, `CsvStreamBuilder`, and `CsvUpload` preconfigured with the application's settings:

- `service.download("report.csv")?` -> `CsvDownload`
- `service.stream("report.csv")?` -> `CsvStreamBuilder`
- `service.upload()` -> `CsvUpload`

## Configuration (`CsvConfig`)

All settings have safe defaults and can be overridden through environment variables:

| Environment variable | Field | Default | Notes |
| --- | --- | --- | --- |
| `CSV_DELIMITER` | `delimiter` | `,` | Must be `,`, `;`, or `\t` when `CSV_ESCAPE_FORMULAS=true` (the default); any other printable ASCII byte fails boot unless `CSV_ESCAPE_FORMULAS=false` |
| `CSV_ENCLOSURE` | `enclosure` | `"` | Must be `"` when `CSV_ESCAPE_FORMULAS=true` (the default); any other printable ASCII byte or `\t` fails boot unless `CSV_ESCAPE_FORMULAS=false` |
| `CSV_ESCAPE` | `escape` | unset (`None`) | Must be unset or empty when `CSV_ESCAPE_FORMULAS=true` (the default); setting a single ASCII escape byte fails boot unless `CSV_ESCAPE_FORMULAS=false` |
| `CSV_ESCAPE_FORMULAS` | `escape_formulas` | `true` | Applies `EscapeFormula::strict()` and first-record `sep=` guarding after caller formatters on downloads and streams |
| `CSV_OUTPUT_BOM` | `output_bom` | unset (`None`) | Must be unset or `UTF-8` when `CSV_ESCAPE_FORMULAS=true` (the default); `UTF-16LE`, `UTF-16BE`, `UTF-32LE`, and `UTF-32BE` fail boot unless `CSV_ESCAPE_FORMULAS=false` |
| `CSV_MAX_UPLOAD_BYTES` | `upload_limits.max_input_bytes` | `10485760` (10 MiB) | Positive integer; checked before opening and enforced during streaming |
| `CSV_MAX_OUTPUT_BYTES` | `upload_limits.max_output_bytes` | `10485760` (10 MiB) | Caps transcoding and buffered downloads |
| `CSV_MAX_MATERIALIZED_BYTES` | `upload_limits.max_materialized_bytes` | `10485760` (10 MiB) | Caps materialized tables and buffered download rows |
| `CSV_MAX_RECORDS` | `upload_limits.max_records` | `50000` | Positive integer |
| `CSV_MAX_RECORD_BYTES` | `upload_limits.max_record_bytes` | `262144` (256 KiB) | Positive integer |
| `CSV_MAX_FIELD_BYTES` | `upload_limits.max_field_bytes` | `65536` (64 KiB) | Positive integer |
| `CSV_MAX_FIELDS_PER_RECORD` | `upload_limits.max_fields_per_record` | `256` | Positive integer |

Invalid environment values, conflicting controls, or zero limits fail application boot with `ConfigError`.

## Download responses (`CsvDownload`)

`CsvDownload` encodes rows into a buffered `laravel::http::Response` with `Content-Type: text/csv; charset=utf-8`, RFC 6266 `Content-Disposition`, `Content-Transfer-Encoding: binary`, `Content-Description: File Transfer`, and `X-Content-Type-Options: nosniff`.

- `CsvDownload::new(filename)` validates the filename immediately (`/` and `\` and control characters are rejected with `CsvError::InvalidArgument`).
- Strict formula escaping is enabled by default and always runs after caller-registered formatters. Pass `.escape_formulas(false)` only for exports that will never be opened in spreadsheet software (and attach `EscapeFormula::new()` via `.add_formatter(...)` if you specifically want PHP-exact non-strict escaping).
- Call `.build()?` when you want to handle encoding or validator errors explicitly; `IntoResponse` maps unexpected build failures to a generic HTTP 500 without exposing CSV cell contents.

## Streaming responses (`CsvStreamBuilder` and `CsvStream`)

`CsvStreamBuilder` streams rows chunk by chunk over `laravel::http::Streamed::channel` without buffering the whole CSV in memory:

- Set chunk flush size with `.chunk_bytes(bytes)` (clamped to `1 KiB..=64 KiB`, default `16 KiB`).
- Each record is formatted, formula-escaped, validated, and staged atomically before bytes are pushed into the stream buffer.
- Returning an error from the producer closure flushes only previously completed records and signals an incomplete response so the browser does not save a truncated file as complete.
- Output BOM (when set) is written with the first accepted record.

## Bounded multipart uploads (`CsvUpload`)

`CsvUpload` opens a `laravel::http::UploadedFile` and returns a `Reader<'static>` bounded by `Limits::strict()` (or the configured `CsvConfig::upload_limits`):

- Rejects uploads whose reported `size()` exceeds `max_input_bytes` before opening the file.
- On Unix, opens the temporary upload path with `O_NOFOLLOW | O_NONBLOCK` and verifies `metadata.is_file()` on the opened descriptor, rejecting symlinks, directories, FIFOs, and device nodes.
- Wraps the file descriptor in a counting reader capped at `max_input_bytes` so concurrent file growth cannot exceed the byte budget.
- Streams UTF-8 uploads directly from disk in a single pass. Call `.input_encoding("ISO-8859-1")` or `.input_encoding("UTF-16LE")` to transcode legacy encodings to UTF-8 within the same byte cap.
