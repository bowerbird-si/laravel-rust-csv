//! Laravel adapter integration tests.

use std::fs;
use std::io::Write;
use std::sync::{Arc, Mutex};

use http_body_util::BodyExt;
use laravel::Application;
use laravel::axum::{body::Body, http};
use laravel::config::Env;
use laravel::http::{IntoResponse, StatusCode, UploadedFile, client::Attachment};
use laravel::testing::MakesHttpRequests;
use laravel::validation::Valid;
use laravel_rust_csv::{
    Bom, CsvConfig, CsvDownload, CsvError, CsvService, CsvServiceProvider, CsvStreamBuilder, CsvUpload,
    LimitKind, Limits, Quoting,
};
use tower::ServiceExt;

#[test]
fn config_defaults() {
    let config = CsvConfig::default();
    assert_eq!(config.delimiter, b',');
    assert_eq!(config.enclosure, b'"');
    assert_eq!(config.escape, None);
    assert!(config.escape_formulas);
    assert_eq!(config.output_bom, None);
    assert_eq!(config.upload_limits, Limits::strict());
    config.validate().unwrap();
}

#[tokio::test]
async fn provider_reads_environment_and_resolves_singleton() {
    let app = Application::configure()
        .replace_env(Env::default())
        .with_envs([
            ("CSV_DELIMITER", ";"),
            ("CSV_ENCLOSURE", "'"),
            ("CSV_ESCAPE", "~"),
            ("CSV_ESCAPE_FORMULAS", "off"),
            ("CSV_OUTPUT_BOM", "UTF-8"),
            ("CSV_MAX_UPLOAD_BYTES", "128"),
            ("CSV_MAX_RECORDS", "12"),
            ("CSV_MAX_RECORD_BYTES", "64"),
            ("CSV_MAX_FIELD_BYTES", "32"),
            ("CSV_MAX_FIELDS_PER_RECORD", "8"),
        ])
        .with_providers(|providers| {
            providers.add(CsvServiceProvider::new());
        })
        .create();
    let service = app.resolve::<CsvService>().await;
    let second = app.resolve::<CsvService>().await;
    assert!(std::ptr::eq(&*service, &*second));
    let config = service.config();
    assert_eq!(config.delimiter, b';');
    assert_eq!(config.enclosure, b'\'');
    assert_eq!(config.escape, Some(b'~'));
    assert!(!config.escape_formulas);
    assert_eq!(config.output_bom, Some(Bom::Utf8));
    assert_eq!(
        config.upload_limits,
        Limits::strict()
            .with_max_input_bytes(128)
            .with_max_records(12)
            .with_max_record_bytes(64)
            .with_max_field_bytes(32)
            .with_max_fields_per_record(8)
    );

    let body = service
        .download("report.csv")
        .unwrap()
        .record(["=1", "x"])
        .into_response()
        .into_http()
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(&body[..], b"\xef\xbb\xbf=1;x\n");

    let app = Application::configure()
        .replace_env(Env::default())
        .with_env("CSV_ESCAPE", "")
        .with_providers(|providers| {
            providers.add(CsvServiceProvider::new());
        })
        .create();
    assert_eq!(app.resolve::<CsvService>().await.config().escape, None);
}

#[tokio::test]
async fn provider_rejects_invalid_settings_on_boot() {
    for (name, value, message) in [
        ("CSV_DELIMITER", "\"", "must be distinct"),
        ("CSV_ESCAPE", "\\", "CSV_ESCAPE must be unset"),
        ("CSV_MAX_RECORDS", "0", "CSV_MAX_RECORDS must be positive"),
    ] {
        let app = Application::configure()
            .replace_env(Env::default())
            .with_env(name, value)
            .with_providers(|providers| {
                providers.add(CsvServiceProvider::new());
            })
            .create();
        let error = app.boot().await.unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
    for (name, value) in [
        ("CSV_DELIMITER", "é"),
        ("CSV_ENCLOSURE", "ab"),
        ("CSV_ESCAPE", "ab"),
        ("CSV_ESCAPE_FORMULAS", "maybe"),
        ("CSV_OUTPUT_BOM", "ISO-8859-1"),
        ("CSV_MAX_UPLOAD_BYTES", "-1"),
    ] {
        let env = Env::from_iter([(name, value)]);
        let config = CsvConfig::from_env(&env);
        let error = config.validate().unwrap_err();
        assert!(error.to_string().contains(name), "{error}");

        let result = Application::configure()
            .replace_env(env)
            .with_providers(|providers| {
                providers.add(CsvServiceProvider::new());
            })
            .try_create();
        let Err(error) = result else {
            panic!("{name} was accepted")
        };
        assert!(error.to_string().contains(name), "{error}");
    }
}

#[tokio::test]
async fn download_sets_rfc6266_headers_and_escapes_formulas() {
    let response = CsvDownload::new("report.csv")
        .unwrap()
        .output_bom(Some(Bom::Utf8))
        .header(["value"])
        .records([[" =SUM(A1)"], ["=1+1"]])
        .build()
        .unwrap();
    let headers = response.headers();
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"report.csv\""
    );
    assert_eq!(headers["content-type"], "text/csv; charset=utf-8");
    assert_eq!(headers["content-transfer-encoding"], "binary");
    assert_eq!(headers["content-description"], "File Transfer");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    let bytes = response
        .into_http()
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(&bytes[..], b"\xef\xbb\xbfvalue\n\"' =SUM(A1)\"\n'=1+1\n");

    let response = CsvDownload::new("café.csv")
        .unwrap()
        .content_type("application/csv")
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"caf.csv\"; filename*=UTF-8''caf%c3%a9.csv"
    );
    assert_eq!(response.headers()["content-type"], "application/csv");
}

#[tokio::test]
async fn formula_escaping_runs_last_and_can_be_disabled() {
    let trim = |fields: Vec<Option<String>>| {
        fields
            .into_iter()
            .map(|field| field.map(|field| field.trim().to_owned()))
            .collect()
    };
    for (enabled, expected) in [(true, "'=SUM(A1)\n"), (false, "=SUM(A1)\n")] {
        let body = CsvDownload::new("report.csv")
            .unwrap()
            .record([" =SUM(A1)"])
            .add_formatter(trim)
            .escape_formulas(enabled)
            .into_response()
            .into_http()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        assert_eq!(&body[..], expected.as_bytes());
    }
}

#[tokio::test]
async fn invalid_headers_and_failed_buffered_exports_are_rejected() {
    for filename in ["", "a/b.csv", "a\\b.csv", "a\r\nb.csv"] {
        assert!(CsvDownload::new(filename).is_err());
        assert!(CsvStreamBuilder::new(filename).is_err());
    }
    assert!(
        CsvDownload::new("ok.csv")
            .unwrap()
            .content_type("text/csv\r\nx-test: x")
            .is_err()
    );
    assert!(CsvStreamBuilder::new("ok.csv").unwrap().content_type("").is_err());

    let response = CsvDownload::new("ok.csv")
        .unwrap()
        .record(["private cell"])
        .add_validator("private validator", |_| false)
        .into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let bytes = response
        .into_http()
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(&bytes[..], b"CSV export failed");

    for quoting in [Quoting::None, Quoting::EscapeOnly] {
        assert!(
            CsvDownload::new("ok.csv")
                .unwrap()
                .quoting(quoting)
                .record(["safe"])
                .build()
                .is_err()
        );
    }
    assert!(
        CsvDownload::new("ok.csv")
            .unwrap()
            .escape(Some(b'\\'))
            .record(["a\\\",=1+1"])
            .build()
            .is_err()
    );
    assert!(
        CsvDownload::new("ok.csv")
            .unwrap()
            .escape(Some(b'\\'))
            .escape_formulas(false)
            .record(["a\\\",=1+1"])
            .build()
            .is_ok()
    );

    let response = CsvStreamBuilder::new("ok.csv")
        .unwrap()
        .quoting(Quoting::None)
        .stream(|_| async { panic!("invalid settings must not start a stream") })
        .into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let response = CsvStreamBuilder::new("ok.csv")
        .unwrap()
        .escape(Some(b'\\'))
        .stream(|_| async { panic!("invalid settings must not start a stream") })
        .into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let response = CsvStreamBuilder::new("ok.csv")
        .unwrap()
        .quoting(Quoting::EscapeOnly)
        .stream(|_| async { panic!("invalid settings must not start a stream") })
        .into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn streamed_download_emits_bounded_chunks_through_laravel() {
    let app = Application::configure()
        .replace_env(Env::default())
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.get("/stream", || async {
                    CsvStreamBuilder::new("report.csv")
                        .unwrap()
                        .output_bom(Some(Bom::Utf8))
                        .chunk_bytes(1024)
                        .add_formatter(|row| {
                            row.into_iter()
                                .map(|value| value.map(|s| s.trim().to_owned()))
                                .collect()
                        })
                        .stream(|mut writer| async move {
                            writer.write_record([" =SUM(A1)"]).await?;
                            writer.write_record(["x".repeat(4_000)]).await?;
                            writer.write_record(["trailer"]).await
                        })
                });
            });
        })
        .create();

    app.boot().await.unwrap();
    let request = http::Request::get("/api/stream")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = app.into_router().oneshot(request).await.unwrap().into_response();
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "text/csv; charset=utf-8");
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"report.csv\""
    );
    assert_eq!(headers["content-transfer-encoding"], "binary");
    assert_eq!(headers["content-description"], "File Transfer");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-accel-buffering"], "no");
    let mut body = response.into_http().into_body();
    let mut bytes = Vec::new();
    let mut chunks = 0;
    while let Some(frame) = body.frame().await {
        let chunk = frame.unwrap().into_data().unwrap();
        assert!(chunk.len() <= 1024);
        chunks += 1;
        bytes.extend(chunk);
    }
    assert_eq!(chunks, 4);
    let expected = format!("\u{feff}'=SUM(A1)\n{}\ntrailer\n", "x".repeat(4_000));
    assert_eq!(bytes, expected.as_bytes());
}

#[tokio::test]
async fn streamed_validator_failure_preserves_only_complete_records() {
    let response = CsvStreamBuilder::new("report.csv")
        .unwrap()
        .add_validator("length", |row| row.len() == 1)
        .stream(|mut writer| async move {
            writer.write_record([" =SUM(A1)"]).await?;
            writer.write_record(["rejected", "record"]).await?;
            writer.finish().await
        })
        .into_response();
    let mut body = response.into_http().into_body();
    let data = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(&data[..], b"\"' =SUM(A1)\"\n");
    assert!(body.frame().await.unwrap().is_err());
    assert!(body.frame().await.is_none());
}

#[laravel::input]
#[validate(anyone)]
struct ImportForm {
    #[validate(required)]
    file: UploadedFile,
}

#[tokio::test]
async fn multipart_route_reads_header_and_rows() {
    let app = Application::configure()
        .replace_env(Env::default())
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/import", |Valid(form): Valid<ImportForm>| async move {
                    let csv = CsvUpload::new().header_offset(Some(0)).open(&form.file).unwrap();
                    assert_eq!(csv.header().unwrap(), ["item", "count"]);
                    let mut records = csv.records().unwrap();
                    let record = records.next().unwrap().unwrap();
                    assert!(records.next().is_none());
                    (StatusCode::OK, record.get_by_name("item").unwrap().to_owned())
                });
            });
        })
        .create();
    app.post("/api/import")
        .attach(
            "file",
            Attachment::from_data(b"item,count\nfolder,2\n".to_vec(), "report.csv"),
        )
        .await
        .assert_ok()
        .assert_see("folder");
}

async fn upload(bytes: &[u8]) -> UploadedFile {
    let stored = Arc::new(Mutex::new(None));
    let capture = Arc::clone(&stored);
    let app = Application::configure()
        .replace_env(Env::default())
        .with_routing(move |routing, _| {
            routing.api(move |route| {
                route.post("/capture", move |Valid(form): Valid<ImportForm>| {
                    let capture = Arc::clone(&capture);
                    async move {
                        *capture
                            .lock()
                            .unwrap_or_else(|error| panic!("upload capture lock: {error}")) = Some(form.file);
                        StatusCode::NO_CONTENT
                    }
                });
            });
        })
        .create();
    app.post("/api/capture")
        .attach("file", Attachment::from_data(bytes.to_vec(), "report.csv"))
        .await
        .assert_status(204);
    stored
        .lock()
        .unwrap_or_else(|error| panic!("upload capture lock: {error}"))
        .take()
        .unwrap_or_else(|| panic!("multipart route did not capture a file"))
}

#[tokio::test]
async fn oversized_upload_is_rejected_before_opening() {
    let file = upload(b"abcd").await;
    fs::remove_file(file.path()).unwrap();
    let error = CsvUpload::new()
        .limits(Limits::strict().with_max_input_bytes(3))
        .open(&file);
    assert!(matches!(
        error,
        Err(CsvError::LimitExceeded {
            kind: LimitKind::InputBytes,
            limit: 3
        })
    ));
}

#[tokio::test]
async fn upload_rejects_growth_after_opening() {
    let file = upload(b"a\n").await;
    let csv = CsvUpload::new()
        .limits(Limits::strict().with_max_input_bytes(4))
        .open(&file)
        .unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(file.path())
        .unwrap()
        .write_all(b"b\nc\nd\n")
        .unwrap();
    let mut records = csv.records().unwrap();
    assert!(records.next().unwrap().is_ok());
    assert!(records.next().unwrap().is_ok());
    assert!(matches!(
        records.next(),
        Some(Err(CsvError::LimitExceeded {
            kind: LimitKind::InputBytes,
            limit: 4
        }))
    ));
    assert!(records.next().is_none());
}

#[tokio::test]
async fn upload_enforces_record_field_column_and_count_limits() {
    let strict = Limits::strict();
    for (bytes, limits, expected) in [
        (
            b"abcdef\n".as_slice(),
            strict.with_max_field_bytes(4),
            LimitKind::FieldBytes,
        ),
        (
            b"ab,cd\n",
            strict.with_max_record_bytes(4),
            LimitKind::RecordBytes,
        ),
        (
            b"a,b,c\n",
            strict.with_max_fields_per_record(2),
            LimitKind::FieldsPerRecord,
        ),
        (b"a\nb\nc\n", strict.with_max_records(2), LimitKind::Records),
    ] {
        let file = upload(bytes).await;
        let reader = CsvUpload::new().limits(limits).open(&file).unwrap();
        let error = reader.count().unwrap_err();
        assert!(
            matches!(error, CsvError::LimitExceeded { kind, .. } if kind == expected),
            "{error}"
        );
    }
}

#[tokio::test]
async fn upload_rejects_directories() {
    let file = upload(b"a\n").await;
    fs::remove_file(file.path()).unwrap();
    fs::create_dir(file.path()).unwrap();
    let result = CsvUpload::new().open(&file);
    fs::remove_dir(file.path()).unwrap();
    assert!(result.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn upload_rejects_symlink_to_regular_file() {
    let target = upload(b"test\n").await;
    let file = upload(b"a\n").await;
    fs::remove_file(file.path()).unwrap();
    std::os::unix::fs::symlink(target.path(), file.path()).unwrap();
    assert!(matches!(
        CsvUpload::new().open(&file),
        Err(CsvError::Io(error)) if error.raw_os_error() == Some(libc::ELOOP)
    ));
}

#[tokio::test]
async fn upload_transcodes_utf16_and_latin1_to_utf8() {
    let mut utf16 = Bom::Utf16Le.as_bytes().to_vec();
    utf16.extend("name\nCafé\n".encode_utf16().flat_map(u16::to_le_bytes));
    for (encoding, bytes) in [("UTF-16LE", utf16.as_slice()), ("ISO-8859-1", b"name\nCaf\xe9\n")] {
        let file = upload(bytes).await;
        let csv = CsvUpload::new()
            .input_encoding(encoding)
            .header_offset(Some(0))
            .open(&file)
            .unwrap();
        assert_eq!(csv.first().unwrap().unwrap().get_by_name("name"), Some("Café"));
    }
}

#[tokio::test]
async fn protected_exports_neutralize_only_first_single_field_separator_directive() {
    fn trim(row: Vec<Option<String>>) -> Vec<Option<String>> {
        row.into_iter()
            .map(|field| field.map(|value| value.trim().to_owned()))
            .collect()
    }

    async fn rows(response: laravel::http::Response) -> Vec<Vec<Option<String>>> {
        let bytes = response
            .into_http()
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        laravel_rust_csv::Reader::from_bytes(bytes.to_vec())
            .escape(None)
            .records()
            .unwrap()
            .map(|row| row.unwrap().into_fields())
            .collect()
    }

    for (input, expected) in [
        ("sep=;", "'sep=;"),
        ("\"sep=,\"", "'\"sep=,\""),
        ("\u{feff}sep=|", "'\u{feff}sep=|"),
        (" sep=\t", "'sep="),
        (" SeP=,", "'SeP=,"),
    ] {
        let buffered = CsvDownload::new("safe.csv")
            .unwrap()
            .output_bom(Some(Bom::Utf8))
            .add_formatter(trim)
            .record([input])
            .record(["sep=;"])
            .build()
            .unwrap();
        let streamed = CsvStreamBuilder::new("safe.csv")
            .unwrap()
            .output_bom(Some(Bom::Utf8))
            .add_formatter(trim)
            .stream(move |mut writer| async move {
                writer.write_record([input]).await?;
                writer.write_record(["sep=;"]).await
            })
            .into_response();
        let expected = vec![vec![Some(expected.to_owned())], vec![Some("sep=;".to_owned())]];
        assert_eq!(rows(buffered).await, expected);
        assert_eq!(rows(streamed).await, expected);
    }
    let buffered = CsvDownload::new("safe.csv")
        .unwrap()
        .record(["sep=;", " ＠SUM"])
        .build()
        .unwrap();
    let streamed = CsvStreamBuilder::new("safe.csv")
        .unwrap()
        .stream(|mut writer| async move { writer.write_record(["sep=;", " ＠SUM"]).await })
        .into_response();
    let expected = vec![vec![Some("sep=;".to_owned()), Some("' ＠SUM".to_owned())]];
    assert_eq!(rows(buffered).await, expected);
    assert_eq!(rows(streamed).await, expected);
}

#[test]
fn protected_export_dialect_rejects_unverified_controls() {
    use laravel_rust_csv::EscapeFormula;

    macro_rules! rejects {
        ($method:ident, $arg:expr) => {
            assert!(matches!(
                CsvDownload::new("safe.csv").unwrap().$method($arg).build(),
                Err(CsvError::InvalidArgument(_))
            ));
            let response = CsvStreamBuilder::new("safe.csv")
                .unwrap()
                .$method($arg)
                .stream(|_| async { panic!("invalid settings must not start a stream") })
                .into_response();
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        };
    }

    rejects!(enclosure, b'\'');
    rejects!(delimiter, b'|');
    rejects!(end_of_line, "\r");
    rejects!(output_bom, Some(Bom::Utf16Le));
    rejects!(formula_escaper, EscapeFormula::new());

    for (setting, value) in [
        ("CSV_DELIMITER", "|"),
        ("CSV_ENCLOSURE", "'"),
        ("CSV_OUTPUT_BOM", "UTF-16LE"),
        ("CSV_MAX_OUTPUT_BYTES", "0"),
        ("CSV_MAX_MATERIALIZED_BYTES", "0"),
    ] {
        assert!(
            CsvConfig::from_env(&Env::from_iter([(setting, value)]))
                .validate()
                .is_err()
        );
    }
}

#[tokio::test]
async fn http_exports_reject_oversized_raw_and_encoded_records() {
    for (limits, fields, kind, maximum) in [
        (
            Limits::strict().with_max_field_bytes(2),
            vec!["abc"],
            LimitKind::FieldBytes,
            2,
        ),
        (
            Limits::strict().with_max_fields_per_record(1),
            vec!["x", "y"],
            LimitKind::FieldsPerRecord,
            1,
        ),
        (
            Limits::strict().with_max_record_bytes(3),
            vec!["abc", "d"],
            LimitKind::RecordBytes,
            3,
        ),
        (
            Limits::strict().with_max_record_bytes(3),
            vec!["\""],
            LimitKind::RecordBytes,
            3,
        ),
    ] {
        let mut config = CsvConfig::default();
        config.upload_limits = limits;
        let error = CsvDownload::new("safe.csv")
            .unwrap()
            .from_config(&config)
            .record(fields.clone())
            .build();
        assert!(
            matches!(error, Err(CsvError::LimitExceeded { kind: got, limit }) if got == kind && limit == maximum)
        );
        let response = CsvStreamBuilder::new("safe.csv").unwrap()
            .limits(limits).stream(move |mut writer| async move {
                writer.write_record(["x"]).await?;
                let error = writer.write_record(fields).await.unwrap_err();
                assert!(matches!(error, CsvError::LimitExceeded { kind: got, limit } if got == kind && limit == maximum));
                Err(error)
            }).into_response();
        let mut body = response.into_http().into_body();
        assert_eq!(
            &body.frame().await.unwrap().unwrap().into_data().unwrap()[..],
            b"x\n"
        );
        assert!(body.frame().await.unwrap().is_err());
    }
}

#[tokio::test]
async fn upload_uses_transcoded_output_limit() {
    let file = upload(&[0xe9, b'\n']).await;
    assert!(matches!(
        CsvUpload::new()
            .input_encoding("ISO-8859-1")
            .limits(Limits::strict().with_max_output_bytes(2))
            .open(&file),
        Err(CsvError::LimitExceeded {
            kind: LimitKind::OutputBytes,
            limit: 2
        })
    ));
}
