//! Compares the Rust implementation with PHP league/csv 9.31.1 fixtures.
#![allow(
    clippy::unwrap_used,
    reason = "Invalid fixture data must fail the integration test"
)]

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use laravel_rust_csv_core::{
    Bom, Buffer, CharsetConverter, ColumnConsistency, ColumnRef, Comparison, CsvControl, CsvError,
    EscapeFormula, FragmentFinder, HtmlConverter, HttpHeaders, Info, JsonConverter, JsonFormat, Limits,
    Quoting, Reader, Record, Result, ResultSet, Statement, SwapDelimiter, Value, Writer, XmlConverter,
};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::Path;

fn load(path: &str, group: &str) -> BTreeMap<String, Json> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../conformance/{path}/{group}.json"));
    let document: Json = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut cases = BTreeMap::new();
    for case in array(&document["cases"]) {
        assert!(
            cases
                .insert(string(&case["id"]).to_owned(), case.clone())
                .is_none()
        );
    }
    cases
}

fn assert_cases(group: &str, ids: &[&str]) {
    let inputs = load("cases", group);
    let fixtures = load("fixtures", group);
    for id in ids {
        let case = &inputs[*id];
        let expected = &fixtures[*id]["out"];
        match run(case) {
            Ok(actual) => assert_eq!(&actual, expected, "{id}"),
            Err(error) => {
                let class = match &error {
                    CsvError::InvalidArgument(_)
                        if matches!(
                            string(&case["fn"]),
                            "http_headers.download" | "escape_formula.escape"
                        ) =>
                    {
                        "InvalidArgumentException"
                    }
                    CsvError::InvalidArgument(_) => "InvalidArgument",
                    CsvError::SyntaxError { .. } => "SyntaxError",
                    CsvError::CannotInsertRecord { .. } => "CannotInsertRecord",
                    CsvError::FragmentNotFound => "FragmentNotFound",
                    _ => panic!("{id}: unexpected Rust error {error:?}"),
                };
                assert_eq!(json!(class), expected["error"], "{id}");
                // The Rust errors use fixed wording for errors where PHP echoes the submitted value.
                match (*id, &error) {
                    ("reader-invalid-delimiter-error", _) => {
                        assert_eq!(error.to_string(), "CSV delimiter must be a single byte")
                    }
                    ("reader-invalid-enclosure-error", _) => {
                        assert_eq!(error.to_string(), "CSV enclosure must be a single byte")
                    }
                    ("reader-header-negative-offset-error", _) => {
                        assert_eq!(error.to_string(), "CSV header offset must be non-negative")
                    }
                    ("statement-invalid-offset-error", _) => {
                        assert_eq!(error.to_string(), "CSV statement offset must be non-negative")
                    }
                    ("statement-invalid-limit-error", _) => {
                        assert_eq!(error.to_string(), "CSV statement limit must be at least -1")
                    }
                    ("escape-formula-invalid-multi-char-special-error", _) => assert_eq!(
                        error.to_string(),
                        "Formula triggers must be single-byte characters distinct from a strict escape"
                    ),
                    ("http-headers-slash-filename-error" | "http-headers-backslash-filename-error", _) => {
                        assert_eq!(
                            error.to_string(),
                            "The filename cannot contain path separators or control characters."
                        )
                    }
                    ("fragment-invalid-first-or-fail-error", _) => assert_eq!(
                        error.to_string(),
                        "The expression contains an invalid or unsupported selection for the tabular data."
                    ),
                    _ => assert_eq!(json!(error.to_string()), expected["message"], "{id}"),
                }
                if let CsvError::CannotInsertRecord { validator, .. } = error {
                    assert_eq!(validator, "column_consistency", "{id}");
                }
            }
        }
    }
}

fn string(value: &Json) -> &str {
    value.as_str().unwrap()
}
fn number(value: &Json) -> isize {
    value.as_i64().unwrap() as isize
}
fn flag(value: &Json) -> bool {
    value.as_bool().unwrap_or(false)
}
fn array(value: &Json) -> &[Json] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn strings(value: &Json) -> Vec<String> {
    array(value).iter().map(|v| string(v).to_owned()).collect()
}
fn input(case: &Json) -> Vec<u8> {
    case["input_b64"].as_str().map_or_else(
        || case["input"].as_str().unwrap_or_default().as_bytes().to_vec(),
        |b64| B64.decode(b64).unwrap(),
    )
}
fn cells(row: &Json) -> Vec<Option<String>> {
    array(row)
        .iter()
        .map(|v| match v {
            Json::Null => None,
            Json::String(s) => Some(s.clone()),
            _ => Some(v.to_string()),
        })
        .collect()
}
fn column(v: &Json) -> ColumnRef {
    if v.is_number() {
        ColumnRef::Index(number(v))
    } else {
        string(v).into()
    }
}
fn columns(v: &Json) -> Vec<ColumnRef> {
    array(v).iter().map(column).collect()
}
fn csv_value(v: &Json) -> Value {
    match v {
        Json::String(s) => Value::String(s.clone()),
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap()), Value::Int),
        Json::Array(list) => Value::List(list.iter().map(csv_value).collect()),
        Json::Null => Value::Null,
        _ => panic!("unsupported fixture value {v}"),
    }
}

fn reader(case: &Json) -> Result<Reader<'static>> {
    configure(Reader::from_bytes(input(case)), case)
}

fn configure(mut reader: Reader<'static>, case: &Json) -> Result<Reader<'static>> {
    if let Some(value) = case["delimiter"].as_str() {
        reader = reader.delimiter(value)?;
    }
    if let Some(value) = case["enclosure"].as_str() {
        reader = reader.enclosure(value)?;
    }
    if let Some(value) = case["escape"].as_str() {
        reader = reader.escape(value.bytes().next());
    }
    if flag(&case["include_empty_records"]) {
        reader = reader.include_empty_records();
    }
    if flag(&case["include_input_bom"]) {
        reader = reader.include_input_bom();
    }
    if case["header_offset"].is_number() {
        reader = reader.header_offset(Some(number(&case["header_offset"])))?;
    }
    if let Some(value) = case["output_bom"].as_str() {
        reader = reader.output_bom(Some(Bom::from_encoding(value)?));
    }
    Ok(reader)
}

fn record_list(record: &Record) -> bool {
    record
        .keys()
        .iter()
        .enumerate()
        .all(|(index, key)| *key == index.to_string())
}

fn row_json(row: &Record) -> Json {
    if record_list(row) {
        json!({"offset": row.offset(), "fields": row.as_slice()})
    } else {
        let pairs = row.keys().iter().zip(row.as_slice()).collect::<Vec<_>>();
        json!({"offset": row.offset(), "fields_assoc": pairs})
    }
}

fn rows_json<'a>(rows: impl IntoIterator<Item = &'a Record>) -> Vec<Json> {
    rows.into_iter().map(row_json).collect()
}

fn table_json(result: &ResultSet) -> Json {
    json!({"header": result.header(), "records": rows_json(result.records())})
}

fn record_bom(bom: Option<Bom>) -> String {
    B64.encode(bom.map_or(&[] as &[u8], Bom::as_bytes))
}

fn run(case: &Json) -> Result<Json> {
    Ok(match string(&case["fn"]) {
        "reader.records" => {
            let reader = reader(case)?;
            let records = reader.map_header(&strings(&case["custom_header"]))?;
            json!({"header": reader.header()?, "records": rows_json(records.records()),
                "count": records.len(), "input_bom_b64": record_bom(reader.input_bom()?)})
        }
        "reader.accessors" => accessors(case)?,
        "reader.transform" => {
            let reader = reader(case)?;
            let result = match string(&case["op"]) {
                "map_header" => reader.map_header(&strings(&case["headers"]))?,
                "select" => reader.select(&columns(&case["columns"]))?,
                "select_all_except" => reader.select_all_except(&columns(&case["columns"]))?,
                "slice" => reader.slice(
                    number(&case["offset"]),
                    case["length"].as_i64().unwrap_or(-1) as isize,
                )?,
                op => panic!("unknown transform {op}"),
            };
            table_json(&result)
        }
        "reader.to_string" => {
            let reader = reader(case)?;
            let chunks = if case["chunk_size"].is_number() {
                reader
                    .chunk(number(&case["chunk_size"]) as usize)?
                    .map(|chunk| chunk.map(|bytes| B64.encode(bytes)))
                    .collect::<Result<Vec<_>>>()?
            } else {
                Vec::new()
            };
            json!({"output_b64": B64.encode(reader.to_bytes()?),
                "input_bom_b64": record_bom(reader.input_bom()?), "output_bom_b64": record_bom(reader.get_output_bom()), "chunks_b64": chunks})
        }
        "writer.write" => writer(case)?,
        "statement.process" => statement(case)?,
        "comparison.from_operator" => {
            let comparison = Comparison::try_from_operator(string(&case["operator"]));
            json!({"matched": comparison.map(|op| format!("{op:?}")), "value": comparison.map(Comparison::operator)})
        }
        "bom.detect" => {
            let bom = Bom::try_from_sequence(input(case));
            json!({"bom": bom.map(|bom| format!("{bom:?}")), "encoding": bom.map(Bom::encoding),
                "length": bom.map(Bom::len), "is_utf8": bom.map(Bom::is_utf8),
                "is_utf16": bom.map(Bom::is_utf16), "is_utf32": bom.map(Bom::is_utf32)})
        }
        "bom.encoding" => {
            let bom = Bom::try_from_encoding(string(&case["encoding"]));
            json!({"bom": bom.map(|bom| format!("{bom:?}")), "encoding": bom.map(Bom::encoding),
                "length": bom.map(Bom::len), "bytes_b64": bom.map(|bom| B64.encode(bom.as_bytes()))})
        }
        "info.delimiter_stats" => {
            let reader = reader(case)?;
            let delimiters = strings(&case["delimiters"])
                .into_iter()
                .map(|s| s.as_bytes()[0])
                .collect::<Vec<_>>();
            let stats: BTreeMap<String, usize> =
                Info::delimiter_stats(&reader, &delimiters, case["limit"].as_i64().unwrap_or(1) as isize)?
                    .into_iter()
                    .map(|(byte, score)| (char::from(byte).to_string(), score))
                    .collect();
            json!({"stats": stats})
        }
        "charset.convert" => charset(case)?,
        "swap_delimiter.read" => {
            let controls = CsvControl::default().delimiter(case["delimiter"].as_str().unwrap_or(","))?;
            let reader = SwapDelimiter::reader(
                Cursor::new(input(case)),
                string(&case["input_delimiter"]).as_bytes(),
                controls,
                Limits::default(),
            )?;
            json!({"records": rows_json(reader.result_set()?.records())})
        }
        "escape_formula.escape" | "escape_formula.unescape" => {
            let formatter = formula(case["escape"].as_str(), &case["special_chars"])?;
            let fields = cells(&case["record"]);
            let row = if case["fn"] == "escape_formula.escape" {
                formatter.escape_record(fields)
            } else {
                formatter.unescape_record(fields)
            };
            json!({"escape": formatter.escape_char(), "special_chars": formatter.special_chars(), "record": row})
        }
        "http_headers.download" => {
            let pairs =
                HttpHeaders::for_file_download(string(&case["filename"]), string(&case["content_type"]))?;
            if pairs.is_empty() {
                json!({"headers": []})
            } else {
                json!({"headers": pairs.into_iter().collect::<BTreeMap<_, _>>()})
            }
        }
        "fragment.find" => {
            let reader = reader(case)?;
            let expression = string(&case["expression"]);
            match case["mode"].as_str() {
                Some("first") => {
                    json!({"found": FragmentFinder.find_first(expression, &reader)?.map(|result| rows_json(result.records()))})
                }
                Some("first_or_fail") => {
                    json!({"found": rows_json(FragmentFinder.find_first_or_fail(expression, &reader)?.records())})
                }
                _ => {
                    json!({"fragments": FragmentFinder.find_all(expression, &reader)?.iter().map(table_json).collect::<Vec<_>>()})
                }
            }
        }
        "html.convert" => {
            let mut converter = HtmlConverter::new().table(
                case["table_class"].as_str().unwrap_or("table-csv-data"),
                case["table_id"].as_str().unwrap_or_default(),
            );
            if let Some(attr) = case["tr_attr"].as_str() {
                converter = converter.tr(attr)?;
            }
            if let Some(attr) = case["td_attr"].as_str() {
                converter = converter.td(attr)?;
            }
            json!({"html": converter.convert(&reader(case)?, &strings(&case["header_record"]), &strings(&case["footer_record"]))?})
        }
        "json.convert" => {
            let format = match case["format"].as_str() {
                Some("ndjson") => JsonFormat::NdJson,
                Some("ndjson_header") => JsonFormat::NdJsonHeader,
                Some("ndjson_header_less") => JsonFormat::NdJsonHeaderLess,
                _ => JsonFormat::Standard,
            };
            let mut converter = JsonConverter::new().format(format);
            if flag(&case["pretty"]) {
                converter = converter.with_pretty_print(case["indent_size"].as_u64().unwrap_or(4) as usize)?;
            }
            if flag(&case["unescaped_slashes"]) {
                converter = converter.with_unescaped_slashes();
            }
            if flag(&case["unescaped_unicode"]) {
                converter = converter.with_unescaped_unicode();
            }
            json!({"json": converter.encode(&reader(case)?)?})
        }
        "xml.convert" => xml(case)?,
        "buffer.ops" => buffer(case)?,
        unexpected => panic!("unknown fixture operation {unexpected}"),
    })
}

fn accessors(case: &Json) -> Result<Json> {
    let reader = reader(case)?;
    Ok(match string(&case["op"]) {
        "first" | "last" | "nth" => {
            let custom = strings(&case["custom_header"]);
            let selected = match (string(&case["op"]), custom.is_empty()) {
                ("first", true) => reader.first()?,
                ("last", true) => reader.last()?,
                ("nth", true) => reader.nth(number(&case["nth"]) as usize)?,
                (op, false) => {
                    let mapped = reader.map_header(&custom)?;
                    match op {
                        "first" => mapped.records().first().cloned(),
                        "last" => mapped.records().last().cloned(),
                        _ => mapped.records().get(number(&case["nth"]) as usize).cloned(),
                    }
                }
                _ => unreachable!(),
            };
            let record = selected.map_or_else(
                || json!([]),
                |r| {
                    if record_list(&r) {
                        json!(r.as_slice())
                    } else {
                        json!(r.to_map())
                    }
                },
            );
            json!({"record": record})
        }
        "value" => json!({"value": reader.value(column(&case["column"]))?}),
        "count" => json!({"count": reader.count()?}),
        "fetch_column" => {
            json!({"values": reader.fetch_column(column(&case["column"]))?.collect::<Result<Vec<_>>>()?})
        }
        "fetch_pairs" => {
            json!({"pairs": reader.fetch_pairs(column(&case["key_column"]), column(&case["value_column"]))?.collect::<Result<Vec<_>>>()?})
        }
        "chunk_by" => {
            let chunks = reader
                .chunk_by(number(&case["chunk_size"]) as usize)?
                .map(|result| result.map(|r| rows_json(r.records())))
                .collect::<Result<Vec<_>>>()?;
            json!({"chunks": chunks})
        }
        op => panic!("unknown accessor {op}"),
    })
}

fn formula(escape: Option<&str>, special: &Json) -> Result<EscapeFormula> {
    let mut formatter = EscapeFormula::new();
    if let Some(escape) = escape {
        formatter = formatter.with_escape(escape.chars().next().unwrap())?;
    }
    formatter.with_special_chars(strings(special))
}

fn consistency(value: &Json) -> ColumnConsistency {
    let count = number(value);
    if count == -1 {
        ColumnConsistency::auto()
    } else {
        ColumnConsistency::fixed(count as usize)
    }
}

fn writer(case: &Json) -> Result<Json> {
    let mut writer = Writer::new(Vec::new());
    if let Some(value) = case["delimiter"].as_str() {
        writer = writer.delimiter(value)?;
    }
    if let Some(value) = case["enclosure"].as_str() {
        writer = writer.enclosure(value)?;
    }
    if let Some(value) = case["escape"].as_str() {
        writer = writer.escape(value.bytes().next())?;
    }
    if let Some(value) = case["end_of_line"].as_str() {
        writer = writer.end_of_line(value);
    }
    writer = writer.quoting(match case["quoting"].as_str() {
        Some("all") => Quoting::All,
        Some("none") => Quoting::None,
        Some("non_numeric") => Quoting::NonNumeric,
        Some("escape_only") => Quoting::EscapeOnly,
        _ => Quoting::Minimal,
    })?;
    if let Some(bom) = case["output_bom"].as_str() {
        writer = writer.output_bom(Some(Bom::from_encoding(bom)?))?;
    }
    if let Some(threshold) = case["flush_threshold"].as_u64() {
        writer = writer.flush_threshold(Some(threshold as usize))?;
    }
    if case["column_consistency"].is_number() {
        writer = writer.column_consistency(consistency(&case["column_consistency"]));
    }
    if flag(&case["trim_formatter"]) {
        writer = writer.add_formatter(|fields| {
            fields
                .into_iter()
                .map(|field| field.map(|value| value.trim().to_owned()))
                .collect()
        });
    }
    if flag(&case["escape_formula"]) {
        let escape = formula(
            case["escape_formula_char"].as_str(),
            &case["escape_formula_special"],
        )?;
        writer = writer.add_formatter(move |fields| escape.escape_record(fields));
    }
    let bytes = writer.insert_all(array(&case["records"]).iter().map(cells))?;
    Ok(
        json!({"bytes": bytes, "output": writer.to_string().ok(), "output_b64": B64.encode(writer.to_bytes())}),
    )
}

fn statement(case: &Json) -> Result<Json> {
    let mut statement = Statement::new();
    for condition in array(&case["where"]) {
        let op = Comparison::from_operator(string(&condition["operator"]))?;
        let join = condition["join"].as_str().unwrap_or("and");
        let value = csv_value(&condition["value"]);
        statement = match (condition["kind"].as_str(), join) {
            (Some("offset"), "and") => statement.and_where_offset(value, op),
            (Some("offset"), "or") => statement.or_where_offset(value, op),
            (Some("offset"), "not") => statement.where_not_offset(value, op),
            (Some("offset"), "xor") => statement.xor_where_offset(value, op),
            (Some("two_columns"), "and") => {
                statement.and_where_column(column(&condition["first"]), column(&condition["second"]), op)
            }
            (Some("two_columns"), "or") => {
                statement.or_where_column(column(&condition["first"]), column(&condition["second"]), op)
            }
            (Some("two_columns"), "not") => {
                statement.where_not_column(column(&condition["first"]), column(&condition["second"]), op)
            }
            (Some("two_columns"), "xor") => {
                statement.xor_where_column(column(&condition["first"]), column(&condition["second"]), op)
            }
            (_, "and") => statement.and_where(column(&condition["column"]), value, op),
            (_, "or") => statement.or_where(column(&condition["column"]), value, op),
            (_, "not") => statement.where_not(column(&condition["column"]), value, op),
            (_, "xor") => statement.xor_where(column(&condition["column"]), value, op),
            (_, join) => panic!("unknown query junction {join}"),
        };
    }
    for order in array(&case["order_by"]) {
        let column = column(&order["column"]);
        statement = if order["direction"] == "desc" {
            statement.order_by_desc(column)
        } else {
            statement.order_by_asc(column)
        };
    }
    if case["offset"].is_number() {
        statement = statement.offset(number(&case["offset"]))?;
    }
    if case["limit"].is_number() {
        statement = statement.limit(number(&case["limit"]))?;
    }
    if case["select"].is_array() {
        statement = statement.select(&columns(&case["select"]));
    }
    if case["select_all_except"].is_array() {
        statement = statement.select_all_except(&columns(&case["select_all_except"]));
    }
    let result = statement.process_with_header(&reader(case)?, &strings(&case["custom_header"]))?;
    Ok(json!({"header": result.header(), "records": rows_json(result.records()), "count": result.len()}))
}

fn charset(case: &Json) -> Result<Json> {
    let converter = CharsetConverter::new(string(&case["input_encoding"]), string(&case["output_encoding"]))?;
    if flag(&case["stream_mode"]) {
        let bytes = converter.convert_stream(
            Cursor::new(input(case)),
            Limits::default(),
            flag(&case["skip_bom_filter"]),
        )?;
        let reader = configure(Reader::from_bytes(bytes), case)?;
        return Ok(table_json(&reader.result_set()?));
    }
    let mut rows = Vec::new();
    for row in array(&case["records"]) {
        let fields = array(row)
            .iter()
            .map(|cell| {
                cell["b64"].as_str().map_or_else(
                    || string(cell).as_bytes().to_vec(),
                    |bytes| B64.decode(bytes).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        rows.push(
            converter
                .convert_record(&fields)?
                .into_iter()
                .map(|cell| B64.encode(cell))
                .collect::<Vec<_>>(),
        );
    }
    Ok(json!({"records_b64": rows}))
}

fn xml(case: &Json) -> Result<Json> {
    if case["check_supports_header"].is_array() {
        return Ok(
            json!({"supports_header": XmlConverter::supports_header(&strings(&case["check_supports_header"]))}),
        );
    }
    let mut converter = XmlConverter::new();
    if let Some(name) = case["root_element"].as_str() {
        converter = converter.root_element(name)?;
    }
    if let Some(name) = case["record_element"].as_str() {
        converter = converter.record_element(name, case["offset_attr"].as_str().unwrap_or_default())?;
    }
    if let Some(value) = case.get("field_element") {
        converter =
            converter.field_element(value.as_str(), case["column_attr"].as_str().unwrap_or_default())?;
    }
    Ok(json!({"xml": converter.import(&reader(case)?)?}))
}

fn buffer(case: &Json) -> Result<Json> {
    let mut buffer = Buffer::new(strings(&case["header"]))?;
    if case["column_consistency"].is_number() {
        buffer = buffer.column_consistency(consistency(&case["column_consistency"]));
    }
    for op in array(&case["ops"]) {
        match string(&op["op"]) {
            "insert" => {
                for row in array(&op["records"]) {
                    buffer.insert(cells(row))?;
                }
            }
            "update" => {
                buffer.update(
                    |row| row.offset() == number(&op["offset"]) as usize,
                    cells(&op["record"]),
                )?;
            }
            "delete" => {
                buffer.delete(|row| array(&op["offsets"]).contains(&json!(row.offset())));
            }
            "truncate" => buffer.truncate(),
            unexpected => panic!("unknown buffer operation {unexpected}"),
        }
    }
    Ok(
        json!({"header": buffer.header(), "records": rows_json(buffer.records()), "count": buffer.len(), "is_empty": buffer.is_empty()}),
    )
}

const READER_RFC4180: (&str, &[&str]) = (
    "reader",
    &[
        "reader-basic-lf",
        "reader-basic-crlf-no-trailing-newline",
        "reader-quoting-commas-and-doubled-quotes",
        "reader-embedded-newlines-lf-and-crlf",
        "reader-utf8-multibyte-and-emoji",
    ],
);

#[test]
fn reader_rfc4180_matches_php_fixtures() {
    assert_cases(READER_RFC4180.0, READER_RFC4180.1);
}

const READER_CONTROLS: (&str, &[&str]) = (
    "reader",
    &[
        "reader-custom-delimiter-semicolon",
        "reader-custom-delimiter-tab-and-single-quote-enclosure",
        "reader-escape-backslash-vs-rfc4180-empty",
        "reader-escape-rfc4180-backslash-literal",
        "reader-invalid-delimiter-error",
        "reader-invalid-enclosure-error",
    ],
);

#[test]
fn reader_controls_matches_php_fixtures() {
    assert_cases(READER_CONTROLS.0, READER_CONTROLS.1);
}

const READER_EMPTY_RECORDS: (&str, &[&str]) = (
    "reader",
    &[
        "reader-empty-records-skipped-by-default",
        "reader-empty-records-included",
        "reader-empty-fields-and-empty-input",
        "reader-completely-empty-input",
    ],
);

#[test]
fn reader_empty_records_matches_php_fixtures() {
    assert_cases(READER_EMPTY_RECORDS.0, READER_EMPTY_RECORDS.1);
}

const READER_MALFORMED_ROWS: (&str, &[&str]) = (
    "reader",
    &[
        "reader-malformed-jagged-rows-with-header",
        "reader-malformed-unclosed-quote-at-eof",
        "reader-malformed-stray-quote-in-unquoted-field",
    ],
);

#[test]
fn reader_malformed_rows_matches_php_fixtures() {
    assert_cases(READER_MALFORMED_ROWS.0, READER_MALFORMED_ROWS.1);
}

const READER_HEADER_MAPPING: (&str, &[&str]) = (
    "reader",
    &[
        "reader-header-offset-nonzero",
        "reader-custom-header-override",
        "reader-header-duplicate-error",
        "reader-header-not-found-error",
        "reader-header-negative-offset-error",
    ],
);

#[test]
fn reader_header_mapping_matches_php_fixtures() {
    assert_cases(READER_HEADER_MAPPING.0, READER_HEADER_MAPPING.1);
}

const READER_ACCESSORS: (&str, &[&str]) = (
    "reader",
    &[
        "reader-accessor-first",
        "reader-accessor-last",
        "reader-accessor-nth",
        "reader-accessor-nth-out-of-bounds",
        "reader-accessor-value-by-name-and-negative-index",
        "reader-accessor-fetch-column-by-name",
        "reader-accessor-fetch-pairs",
        "reader-accessor-count",
        "reader-accessor-chunk-by",
    ],
);

#[test]
fn reader_accessors_matches_php_fixtures() {
    assert_cases(READER_ACCESSORS.0, READER_ACCESSORS.1);
}

const READER_TRANSFORMS: (&str, &[&str]) = (
    "reader",
    &[
        "reader-transform-map-header",
        "reader-transform-select-and-reorder",
        "reader-transform-select-all-except",
        "reader-transform-slice",
    ],
);

#[test]
fn reader_transforms_matches_php_fixtures() {
    assert_cases(READER_TRANSFORMS.0, READER_TRANSFORMS.1);
}

const READER_CHUNK_AND_TO_STRING: (&str, &[&str]) =
    ("bom_charset", &["reader-output-bom-replaces-input-bom"]);

#[test]
fn reader_chunk_and_to_string_matches_php_fixtures() {
    assert_cases(READER_CHUNK_AND_TO_STRING.0, READER_CHUNK_AND_TO_STRING.1);
}

const READER_BOM: (&str, &[&str]) = (
    "bom_charset",
    &[
        "reader-utf8-bom-skipped-before-quoted-header",
        "reader-utf8-bom-included-explicitly",
    ],
);

#[test]
fn reader_bom_matches_php_fixtures() {
    assert_cases(READER_BOM.0, READER_BOM.1);
}

const WRITER_INSERT_AND_QUOTING: (&str, &[&str]) = (
    "writer",
    &[
        "writer-minimal-default",
        "writer-quoting-all",
        "writer-quoting-none",
        "writer-quoting-non-numeric",
        "writer-quoting-non-numeric-dot-delimiter-error",
        "writer-quoting-escape-only",
        "writer-quoting-escape-only-empty-escape-error",
        "writer-custom-delimiter-enclosure-crlf",
        "writer-invalid-flush-threshold-error",
    ],
);

#[test]
fn writer_insert_and_quoting_matches_php_fixtures() {
    assert_cases(WRITER_INSERT_AND_QUOTING.0, WRITER_INSERT_AND_QUOTING.1);
}

const WRITER_COLUMN_CONSISTENCY_AND_FORMATTERS: (&str, &[&str]) = (
    "writer",
    &[
        "writer-column-consistency-auto-pass",
        "writer-column-consistency-auto-fail",
        "writer-column-consistency-fixed-fail",
        "writer-formatter-and-escape-formula",
    ],
);

#[test]
fn writer_column_consistency_and_formatters_matches_php_fixtures() {
    assert_cases(
        WRITER_COLUMN_CONSISTENCY_AND_FORMATTERS.0,
        WRITER_COLUMN_CONSISTENCY_AND_FORMATTERS.1,
    );
}

const WRITER_OUTPUT_BOM: (&str, &[&str]) = ("writer", &["writer-output-bom-utf8"]);

#[test]
fn writer_output_bom_matches_php_fixtures() {
    assert_cases(WRITER_OUTPUT_BOM.0, WRITER_OUTPUT_BOM.1);
}

const ESCAPE_FORMULA: (&str, &[&str]) = (
    "escape_formula",
    &[
        "escape-formula-default-triggers",
        "escape-formula-safe-values-unchanged",
        "escape-formula-leading-escape-char-doubled",
        "escape-formula-unescape-roundtrip",
        "escape-formula-custom-escape-and-special-chars",
        "escape-formula-invalid-multi-char-special-error",
    ],
);

#[test]
fn escape_formula_matches_php_fixtures() {
    assert_cases(ESCAPE_FORMULA.0, ESCAPE_FORMULA.1);
}

const BOM_DETECT_AND_ENCODING: (&str, &[&str]) = (
    "bom_charset",
    &[
        "bom-detect-utf8",
        "bom-detect-utf16-be",
        "bom-detect-utf16-le",
        "bom-detect-utf32-be",
        "bom-detect-utf32-le-disambiguated-from-utf16-le",
        "bom-detect-none",
        "bom-encoding-utf8-alias",
        "bom-encoding-utf16-default-be",
        "bom-encoding-utf32-le",
        "bom-encoding-unknown",
    ],
);

#[test]
fn bom_detect_and_encoding_matches_php_fixtures() {
    assert_cases(BOM_DETECT_AND_ENCODING.0, BOM_DETECT_AND_ENCODING.1);
}

const CHARSET_CONVERTER: (&str, &[&str]) = (
    "bom_charset",
    &[
        "charset-iso8859-1-to-utf8-stream",
        "charset-utf16le-bom-skip-to-utf8-stream",
        "charset-utf16be-bom-skip-to-utf8-stream",
        "charset-utf32le-bom-skip-to-utf8-stream",
        "charset-utf32be-bom-skip-to-utf8-stream",
        "charset-record-convert-utf8-to-iso8859-1",
    ],
);

#[test]
fn charset_converter_matches_php_fixtures() {
    assert_cases(CHARSET_CONVERTER.0, CHARSET_CONVERTER.1);
}

const INFO_DELIMITER_STATS: (&str, &[&str]) = (
    "bom_charset",
    &[
        "info-delimiter-stats-semicolon-wins",
        "info-delimiter-stats-single-column-ignored",
    ],
);

#[test]
fn info_delimiter_stats_matches_php_fixtures() {
    assert_cases(INFO_DELIMITER_STATS.0, INFO_DELIMITER_STATS.1);
}

const SWAP_DELIMITER: (&str, &[&str]) = ("bom_charset", &["swap-delimiter-multibyte-read"]);

#[test]
fn swap_delimiter_matches_php_fixtures() {
    assert_cases(SWAP_DELIMITER.0, SWAP_DELIMITER.1);
}

const STATEMENT_QUERIES_AND_COMPARISONS: (&str, &[&str]) = (
    "statement",
    &[
        "statement-offset-limit",
        "statement-invalid-offset-error",
        "statement-invalid-limit-error",
        "statement-where-equals-and-not-equals",
        "statement-where-or-and-xor-and-not",
        "statement-where-xor",
        "statement-where-ordering-and-between",
        "statement-where-not-between",
        "statement-where-in-and-not-in",
        "statement-where-string-ops",
        "statement-where-regexp-and-not-regexp",
        "statement-where-two-columns",
        "statement-where-offset",
        "statement-order-by-multi-column",
        "statement-combined-pipeline",
        "statement-select-all-except",
        "comparison-aliases-eq",
        "comparison-aliases-neq",
        "comparison-aliases-not-contain",
        "comparison-aliases-unknown",
    ],
);

#[test]
fn statement_queries_and_comparisons_matches_php_fixtures() {
    assert_cases(
        STATEMENT_QUERIES_AND_COMPARISONS.0,
        STATEMENT_QUERIES_AND_COMPARISONS.1,
    );
}

const HTTP_HEADERS: (&str, &[&str]) = (
    "converters_and_fragments",
    &[
        "http-headers-ascii-filename",
        "http-headers-utf8-filename",
        "http-headers-quotes-and-percent-filename",
        "http-headers-empty-filename",
        "http-headers-slash-filename-error",
        "http-headers-backslash-filename-error",
        "http-headers-crlf-content-type-error",
    ],
);

#[test]
fn http_headers_matches_php_fixtures() {
    assert_cases(HTTP_HEADERS.0, HTTP_HEADERS.1);
}

const FRAGMENT_FINDER: (&str, &[&str]) = (
    "converters_and_fragments",
    &[
        "fragment-row-range-and-list",
        "fragment-row-open-end",
        "fragment-col-range",
        "fragment-cell-range",
        "fragment-invalid-first-or-fail-error",
    ],
);

#[test]
fn fragment_finder_matches_php_fixtures() {
    assert_cases(FRAGMENT_FINDER.0, FRAGMENT_FINDER.1);
}

const CONVERTERS: (&str, &[&str]) = (
    "converters_and_fragments",
    &[
        "html-convert-basic-with-header-footer-and-escaping",
        "json-convert-standard",
        "json-convert-ndjson",
        "json-convert-pretty-indent-2",
        "xml-convert-basic-and-escaping",
        "xml-supports-header-valid",
        "xml-supports-header-invalid",
    ],
);

#[test]
fn converters_matches_php_fixtures() {
    assert_cases(CONVERTERS.0, CONVERTERS.1);
}

const BUFFER: (&str, &[&str]) = ("converters_and_fragments", &["buffer-insert-update-delete"]);

#[test]
fn buffer_matches_php_fixtures() {
    assert_cases(BUFFER.0, BUFFER.1);
}

#[test]
fn every_oracle_case_is_exercised() {
    let groups = [
        READER_RFC4180,
        READER_CONTROLS,
        READER_EMPTY_RECORDS,
        READER_MALFORMED_ROWS,
        READER_HEADER_MAPPING,
        READER_ACCESSORS,
        READER_TRANSFORMS,
        READER_CHUNK_AND_TO_STRING,
        READER_BOM,
        WRITER_INSERT_AND_QUOTING,
        WRITER_COLUMN_CONSISTENCY_AND_FORMATTERS,
        WRITER_OUTPUT_BOM,
        ESCAPE_FORMULA,
        BOM_DETECT_AND_ENCODING,
        CHARSET_CONVERTER,
        INFO_DELIMITER_STATS,
        SWAP_DELIMITER,
        STATEMENT_QUERIES_AND_COMPARISONS,
        HTTP_HEADERS,
        FRAGMENT_FINDER,
        CONVERTERS,
        BUFFER,
    ];
    let mut selected = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (group, ids) in groups {
        for &id in ids {
            assert!(
                selected.entry(group).or_default().insert(id),
                "duplicate case {id}"
            );
        }
    }
    let mut total = 0;
    for (group, ids) in selected {
        let inputs = load("cases", group);
        let fixtures = load("fixtures", group);
        assert_eq!(ids, inputs.keys().map(String::as_str).collect());
        assert_eq!(ids, fixtures.keys().map(String::as_str).collect());
        total += ids.len();
    }
    assert_eq!(total, 118);
}
