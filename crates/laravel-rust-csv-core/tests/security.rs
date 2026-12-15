//! Security bounds and defensive behavior of PHP-equivalent CSV operations.

use laravel_rust_csv_core::{
    Bom, Buffer, CharsetConverter, ColumnRef, Comparison, CsvControl, CsvError, CsvStreamReader,
    EscapeFormula, FragmentFinder, HtmlConverter, HttpHeaders, JsonConverter, JsonFormat, LimitKind, Limits,
    Reader, Statement, SwapDelimiter, Value, Writer, XmlConverter,
};
use serde::Deserialize;
use std::io::{self, BufRead, BufReader, Cursor, Read};

fn limit(error: CsvError, expected_kind: LimitKind, expected_limit: usize) {
    match error {
        CsvError::LimitExceeded { kind, limit, .. } => {
            assert_eq!(kind, expected_kind);
            assert_eq!(limit, expected_limit);
        }
        other => panic!("unexpected failure: {other:?}"),
    }
}

#[test]
fn parser_enforces_all_limits() {
    let checks = [
        (
            "xxxx",
            Limits::strict().with_max_field_bytes(3),
            LimitKind::FieldBytes,
            3,
        ),
        (
            "abc,def\n",
            Limits::strict().with_max_record_bytes(7),
            LimitKind::RecordBytes,
            7,
        ),
        (
            "a,b,c",
            Limits::strict().with_max_fields_per_record(2),
            LimitKind::FieldsPerRecord,
            2,
        ),
        (
            "\na\n",
            Limits::strict().with_max_records(1),
            LimitKind::Records,
            1,
        ),
        (
            "\u{feff}a\n",
            Limits::strict().with_max_input_bytes(4),
            LimitKind::InputBytes,
            4,
        ),
    ];
    for (input, caps, kind, max) in checks {
        let reader = Reader::from_str(input).limits(caps);
        limit(reader.count().unwrap_err(), kind, max);
    }
    let input = "a".repeat(Limits::strict().max_field_bytes + 1);
    limit(
        Reader::from_str(&input)
            .limits(Limits::strict())
            .count()
            .unwrap_err(),
        LimitKind::FieldBytes,
        64 << 10,
    );
    assert_eq!(
        Reader::from_str(&input)
            .limits(Limits::unlimited())
            .count()
            .unwrap(),
        1
    );
}

struct InfiniteRow {
    remaining_budget: usize,
}

impl Read for InfiniteRow {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let chunk = self.fill_buf()?;
        let amount = out.len().min(chunk.len());
        out[..amount].copy_from_slice(&chunk[..amount]);
        self.consume(amount);
        Ok(amount)
    }
}

impl BufRead for InfiniteRow {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        assert!(
            self.remaining_budget > 0,
            "the reader attempted to consume beyond its field bound"
        );
        Ok(b"x")
    }

    fn consume(&mut self, amount: usize) {
        self.remaining_budget -= amount;
    }
}

#[test]
fn parser_stops_consuming_an_unterminated_field() {
    let caps = Limits::strict().with_max_field_bytes(64);
    let bytes = InfiniteRow { remaining_budget: 66 };
    let mut rows = CsvStreamReader::with_options(bytes, CsvControl::default(), caps, false);
    limit(rows.next().unwrap().unwrap_err(), LimitKind::FieldBytes, 64);
    assert!(rows.next().is_none());
}

#[test]
fn buffered_stream_handles_bom_and_late_header_across_one_byte_reads() {
    let input = "\u{feff}\"metadata\",ignored\r\nid,name\r\n\r\n1,Example\r\n";
    let reader = Reader::from_reader(BufReader::with_capacity(1, Cursor::new(input)))
        .header_offset(Some(1))
        .unwrap()
        .include_empty_records();
    assert_eq!(reader.input_bom().unwrap(), Some(Bom::Utf8));
    assert_eq!(reader.header().unwrap(), ["id", "name"]);
    let mut rows = reader.records().unwrap();
    let before_header = rows.next().unwrap().unwrap();
    assert_eq!(before_header.offset(), 0);
    assert_eq!(before_header.get_by_name("id"), Some("metadata"));
    let empty = rows.next().unwrap().unwrap();
    assert_eq!(empty.offset(), 2);
    assert_eq!(empty.as_slice(), &[None, None]);
    assert_eq!(rows.next().unwrap().unwrap().get_by_name("name"), Some("Example"));
    assert!(rows.next().is_none());
}

#[test]
fn sorted_queries_bound_buffered_rows() {
    let reader = Reader::from_str("2\n1\n3\n").limits(Limits::strict().with_max_sort_records(2));
    limit(
        Statement::new()
            .order_by_asc(0isize)
            .process(&reader)
            .unwrap_err(),
        LimitKind::SortRecords,
        2,
    );
    limit(
        reader.sorted(|a, b| a.get(0).cmp(&b.get(0))).unwrap_err(),
        LimitKind::SortRecords,
        2,
    );
    let table = Statement::new()
        .and_where(0isize, Value::from("1"), Comparison::NotEquals)
        .order_by_desc(0isize)
        .process(&reader)
        .unwrap();
    assert_eq!(table.records()[0].get(0), Some("3"));
}

#[test]
fn strict_formula_guards_spreadsheet_whitespace() {
    let guard = EscapeFormula::strict();
    for prefix in [
        "",
        " ",
        "\t",
        "\r",
        "\n",
        "\x0b",
        "\x0c",
        "\u{feff}",
        "\u{feff} ",
        " \u{feff}\t",
        "  \t\r\n\x0b\x0c",
    ] {
        for trigger in ['=', '-', '+', '@'] {
            let raw = format!("{prefix}{trigger}test");
            let safe = guard.escape_cell(&raw);
            assert_eq!(safe, format!("'{raw}"));
            assert_eq!(guard.unescape_cell(&safe), raw);
        }
    }
    assert!(guard.clone().with_escape('\u{feff}').is_err());
    for raw in ["\nplain", "\x0bplain", "\x0cplain"] {
        assert!(guard.escape_cell(raw).starts_with('\''));
    }
    let customized = guard.with_special_chars(["|", ";"]).unwrap();
    assert_eq!(customized.escape_cell("  |test"), "'  |test");
    assert!(customized.clone().with_escape('\t').is_err());
    assert!(customized.with_special_chars(["'"]).is_err());
}

#[test]
fn default_formula_round_trips_prefixes() {
    let escape = EscapeFormula::new();
    for cell in [
        "",
        "'",
        "''",
        "'ordinary",
        "'=expression",
        "=formula",
        " +formula",
        "日本語",
        "\ttext",
        "\rtext",
    ] {
        assert_eq!(escape.unescape_cell(&escape.escape_cell(cell)), cell);
    }
    assert_eq!(escape.unescape_cell("'normal"), "'normal");
    assert_eq!(escape.escape_cell(" =expression"), " =expression");
}

#[test]
fn download_headers_reject_control_and_path_bytes() {
    for name in [
        "bad\r\nnext",
        "bad\0.csv",
        "../test.csv",
        "dir\\test.csv",
        "bad\x7f.csv",
    ] {
        let error = HttpHeaders::for_file_download(name, "text/csv").unwrap_err();
        assert!(matches!(error, CsvError::InvalidArgument(_)));
        assert!(!error.to_string().contains(name));
    }
    for content_type in ["", " ", "text/csv\r\nnext", "text/csv\0"] {
        assert!(HttpHeaders::for_file_download("safe.csv", content_type).is_err());
    }
    let headers = HttpHeaders::for_file_download("50% \"example\".csv", "text/csv").unwrap();
    let disposition = &headers[3].1;
    assert!(disposition.contains("filename=\"50 \\\"example\\\".csv\""));
    assert!(disposition.contains("filename*=UTF-8''50%25%20%22example%22.csv"));
}

#[test]
fn markup_escapes_values_and_rejects_active_or_invalid_names() {
    let input = "id,text\n1,\"<script>&\"\"'\"\n";
    let reader = Reader::from_str(input).header_offset(Some(0)).unwrap();
    let html = HtmlConverter::new()
        .table("\"&<", "\"example")
        .td("data-col")
        .unwrap()
        .convert(&reader, &[], &[])
        .unwrap();
    assert!(html.contains("class=\"&quot;&amp;&lt;\""));
    assert!(html.contains("&lt;script&gt;&amp;&quot;&#039;"));
    for attr in ["onclick", "style", "data-a\" onclick=\"x", "data-x\ny"] {
        assert!(HtmlConverter::new().td(attr).is_err());
    }

    let xml = XmlConverter::new()
        .field_element(Some("entry"), "name")
        .unwrap()
        .import(&reader)
        .unwrap();
    assert!(xml.contains("<entry name=\"text\">&lt;script&gt;&amp;\"'</entry>"));
    for name in ["a/><script", "1bad", "contains space", "bad\0name", "a:unbound"] {
        assert!(!XmlConverter::supports_header(&[name.to_owned()]));
        assert!(XmlConverter::new().root_element(name).is_err());
        assert!(XmlConverter::new().field_element(Some("item"), name).is_err());
    }
    assert!(XmlConverter::supports_header(&[
        "résultat".to_owned(),
        "列".to_owned()
    ]));
    assert!(
        XmlConverter::new()
            .import(&Reader::from_str("bad\0value\n"))
            .is_err()
    );
}

#[test]
fn regular_expressions_enforce_source_and_compiled_size_limits() {
    let reader = Reader::from_str("Abbb\nabc\n").limits(Limits::strict().with_max_regex_size_bytes(64));
    let large_pattern = format!("/{}/", "a".repeat(65));
    let statement = Statement::new().and_where(0isize, Value::String(large_pattern), Comparison::Regexp);
    limit(
        statement.process(&reader).unwrap_err(),
        LimitKind::RegexSizeBytes,
        64,
    );
    let compiled = Statement::new().and_where(0isize, Value::from("/a{10000}/"), Comparison::Regexp);
    limit(
        compiled.process(&reader).unwrap_err(),
        LimitKind::RegexSizeBytes,
        64,
    );
    let reader = reader.limits(Limits::strict());
    let statement = Statement::new().and_where(0isize, Value::from("/^ab+$/i"), Comparison::Regexp);
    assert_eq!(statement.process(&reader).unwrap().len(), 1);
    for pattern in [r"/^a(?=b)/", r"/(b)\1/"] {
        let statement = Statement::new().and_where(0isize, Value::from(pattern), Comparison::Regexp);
        assert!(matches!(statement.process(&reader), Err(CsvError::Query)));
    }
}

#[derive(Debug, Deserialize, PartialEq)]
struct TypedRow {
    id: u32,
    active: bool,
    label: Option<String>,
}

#[test]
fn serde_maps_named_and_positional_records() {
    let reader = Reader::from_str("id,active,label\n12,1,Example\n13,false\n")
        .header_offset(Some(0))
        .unwrap();
    let rows = reader
        .deserialize_records::<TypedRow>()
        .unwrap()
        .collect::<laravel_rust_csv_core::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            TypedRow {
                id: 12,
                active: true,
                label: Some("Example".to_owned())
            },
            TypedRow {
                id: 13,
                active: false,
                label: None
            },
        ]
    );
    let record = Reader::from_str("42,\"ordinary\"\n");
    assert_eq!(
        record
            .deserialize_records::<(u32, String)>()
            .unwrap()
            .next()
            .unwrap()
            .unwrap(),
        (42, "ordinary".to_owned())
    );
    let broken = Reader::from_str("id,active,label\nprivate-value,yes,hidden\n")
        .header_offset(Some(0))
        .unwrap();
    let error = broken
        .deserialize_records::<TypedRow>()
        .unwrap()
        .next()
        .unwrap()
        .unwrap_err();
    assert!(matches!(error, CsvError::Deserialize { offset: 1, .. }));
    assert!(!error.to_string().contains("private-value"));
    assert!(!format!("{error:?}").contains("hidden"));
}

#[test]
fn buffer_uses_rust_record_iterators() {
    let maximum = 2 * (size_of::<laravel_rust_csv_core::Record>() + 2 * size_of::<Option<String>>() + 2);
    let reader = Reader::from_str("a,b\n1,2\n").limits(
        Limits::strict()
            .with_max_input_bytes(8)
            .with_max_materialized_bytes(maximum),
    );
    let mut buffer = Buffer::from_reader(&reader).unwrap();
    assert_eq!(buffer.records().count(), 2);
    let proposed = vec![Some("too long".to_owned()), None];
    limit(
        buffer.update(|_| true, proposed).unwrap_err(),
        LimitKind::MaterializedBytes,
        maximum,
    );
    assert_eq!(buffer.records().next().unwrap().get(0), Some("a"));
}

#[test]
fn transcoding_and_swapping_use_rust_adapters() {
    let input = [0xff, 0xfe, 0, 0, b'A', 0, 0, 0];
    let cvt = CharsetConverter::new("utf8", "UTF-8").unwrap();
    let out = cvt
        .convert_stream(Cursor::new(input), Limits::strict(), true)
        .unwrap();
    assert_eq!(out, b"A");
    let cvt = CharsetConverter::new("windows-1252", "UTF-8").unwrap();
    assert_eq!(cvt.convert(b"\x80").unwrap(), "€".as_bytes());
    assert_eq!(
        SwapDelimiter::output(b"a,b\n", b',', "§".as_bytes()).unwrap(),
        "a§b\n".as_bytes()
    );
}

#[test]
fn reader_callback_transforms() {
    let r = Reader::from_str("id,name\n1,Example\n2,Other\n")
        .header_offset(Some(0))
        .unwrap();
    assert!(r.exists(|row| row.get_by_name("name") == Some("Other")).unwrap());
    assert_eq!(
        r.filter(|row| row.get_by_name("id") == Some("1")).unwrap().len(),
        1
    );
    assert!(!r.each(|row| row.offset() < 2).unwrap());
    assert_eq!(r.reduce(0, |sum, row| sum + row.offset()).unwrap(), 3);
    assert_eq!(
        r.map(|row| row.offset())
            .unwrap()
            .collect::<laravel_rust_csv_core::Result<Vec<_>>>()
            .unwrap(),
        [1, 2]
    );
}

#[test]
fn conditional_query_and_ndjson_layouts() {
    let reader = Reader::from_str("b,a\na,1\nb,2\n")
        .header_offset(Some(0))
        .unwrap();
    let query = Statement::new().when(true, |s| s.select(&[ColumnRef::from("a")]));
    assert_eq!(query.process(&reader).unwrap().header(), ["a"]);
    let json = JsonConverter::new()
        .format(JsonFormat::NdJsonHeader)
        .encode(&reader)
        .unwrap();
    assert_eq!(json, "[\"b\",\"a\"]\n[\"a\",\"1\"]\n[\"b\",\"2\"]\n");
    let json = JsonConverter::new()
        .format(JsonFormat::NdJsonHeaderLess)
        .encode(&reader)
        .unwrap();
    assert_eq!(json, "[\"a\",\"1\"]\n[\"b\",\"2\"]\n");
}

#[test]
fn fragment_ranges_never_allocate_from_unbounded_coordinates() {
    let reader = Reader::from_str("a,b\n1,2\n");
    let result = FragmentFinder
        .find_all("col=1-18446744073709551615", &reader)
        .unwrap();
    assert_eq!(result[0].len(), 2);
    assert!(FragmentFinder.find_first_or_fail("cell=0,0-*", &reader).is_err());
    assert_eq!(
        FragmentFinder.find_all("cell=1,1;2,2-*", &reader).unwrap().len(),
        2
    );
}

#[test]
fn writer_formats_and_validates_before_writing() {
    let mut writer = Writer::new(Vec::new())
        .add_formatter(|fields| {
            fields
                .into_iter()
                .map(|field| field.map(|value| value.trim().to_owned()))
                .collect()
        })
        .add_validator("single-character", |fields| {
            fields.first().and_then(Option::as_deref) == Some("x")
        });
    assert!(writer.insert_one([Some("different".to_owned())]).is_err());
    assert!(writer.to_bytes().is_empty());
    assert_eq!(writer.insert_one([Some(" x ".to_owned())]).unwrap(), 2);
    assert_eq!(writer.into_inner().unwrap(), b"x\n");
}

#[test]
fn file_reader_replays_a_temporary_path() {
    use std::io::Write as _;
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(b"a,b\n1,2\n").unwrap();
    let reader = Reader::from_path(file.path())
        .unwrap()
        .header_offset(Some(0))
        .unwrap();
    assert_eq!(reader.header().unwrap(), ["a", "b"]);
    assert_eq!(reader.count().unwrap(), 1);
    assert_eq!(reader.to_string_output().unwrap(), "a,b\n1,2\n");
}

#[test]
fn materializing_jagged_records_bounds_generated_padding() {
    let reader = Reader::from_str("a,b,c,d,e\nx\nx\nx\n")
        .header_offset(Some(0))
        .unwrap()
        .limits(Limits::strict().with_max_materialized_bytes(300));
    assert_eq!(reader.count().unwrap(), 3);
    limit(
        reader.result_set().unwrap_err(),
        LimitKind::MaterializedBytes,
        300,
    );
    limit(
        Statement::new().process(&reader).unwrap_err(),
        LimitKind::MaterializedBytes,
        300,
    );
}

#[test]
fn buffer_preserves_imported_offsets_and_merges_positional_updates() {
    let mut buffer = Buffer::from_reader(&Reader::from_str("a,b\n\nc,d\n")).unwrap();
    assert_eq!(
        buffer.records().map(|row| row.offset()).collect::<Vec<_>>(),
        [0, 2]
    );
    assert_eq!(
        buffer
            .update(|row| row.offset() == 2, vec![Some("e".to_owned())])
            .unwrap(),
        1
    );
    let last = buffer.records().last().unwrap();
    assert_eq!(last.as_slice(), &[Some("e".to_owned()), Some("d".to_owned())]);
    assert_eq!(buffer.insert(vec![Some("f".to_owned())]).unwrap(), 3);
}

#[test]
fn quoting_modes_match_backslash_and_enclosure_rules() {
    use laravel_rust_csv_core::Quoting;
    let input = [Some(String::from_utf8(vec![b'\\', b'\\', b'"']).unwrap())];
    let mut minimal = Writer::new(Vec::new());
    minimal.insert_one(&input).unwrap();
    assert_eq!(minimal.to_bytes(), [b'"', b'\\', b'\\', b'"', b'"', b'\n']);
    for mode in [Quoting::All, Quoting::NonNumeric] {
        let mut writer = Writer::new(Vec::new()).quoting(mode).unwrap();
        writer.insert_one(&input).unwrap();
        assert_eq!(writer.to_bytes(), [b'"', b'\\', b'\\', b'"', b'"', b'"', b'\n']);
    }
}

#[test]
fn html_without_sections_and_delimiter_sampling_match_php() {
    let reader = Reader::from_str("heading\na,b\n");
    let html = HtmlConverter::new().convert(&reader, &[], &[]).unwrap();
    assert_eq!(
        html,
        "<table class=\"table-csv-data\"><tr><td>heading</td></tr><tr><td>a</td><td>b</td></tr></table>"
    );
    let stats = laravel_rust_csv_core::Info::delimiter_stats(&reader, b",;", 1).unwrap();
    assert_eq!(stats[&b','], 0);
    let stats = laravel_rust_csv_core::Info::delimiter_stats(&reader, b",;", -1).unwrap();
    assert_eq!(stats[&b','], 3);
}

#[test]
fn buffered_converters_limit_repeated_header_keys() -> laravel_rust_csv_core::Result<()> {
    let name = "column".repeat(12);
    let csv = format!("{name}\na\nb\nc\n");
    let maximum = 200;
    let reader = Reader::from_str(&csv)
        .header_offset(Some(0))?
        .limits(Limits::default().with_max_output_bytes(maximum));
    for result in [
        JsonConverter::new().encode(&reader),
        HtmlConverter::new().td("data-column")?.convert(&reader, &[], &[]),
        XmlConverter::new().field_element(None, "")?.import(&reader),
    ] {
        limit(result.unwrap_err(), LimitKind::OutputBytes, maximum);
    }
    let json = JsonConverter::new().max_output_bytes(300).encode(&reader)?;
    assert_eq!(json.matches(&name).count(), 3);
    Ok(())
}

#[test]
fn json_save_counts_bytes_and_checks_budget_before_opening_file() -> laravel_rust_csv_core::Result<()> {
    let reader = Reader::from_str("x\né/\n").header_offset(Some(0))?;
    let file = tempfile::NamedTempFile::new()?;
    let expected = br#"[{"x":"\u00e9\/"}]"#;
    assert_eq!(JsonConverter::new().save(&reader, file.path())?, expected.len());
    assert_eq!(std::fs::read(file.path())?, expected);

    let maximum = expected.len() - 1;
    limit(
        JsonConverter::new()
            .max_output_bytes(maximum)
            .save(&reader, file.path())
            .unwrap_err(),
        LimitKind::OutputBytes,
        maximum,
    );
    assert_eq!(std::fs::read(file.path())?, expected);
    Ok(())
}

#[test]
fn dense_empty_fields_charge_every_materialized_slot() -> laravel_rust_csv_core::Result<()> {
    use laravel_rust_csv_core::Record;
    let budget = size_of::<Record>() + 16 * size_of::<Option<String>>();
    let limits = Limits::strict().with_max_materialized_bytes(budget);
    let reader = Reader::from_str(&",,,,,,,,,,,,,,,\n".repeat(3)).limits(limits);
    assert!(
        reader
            .first()?
            .unwrap()
            .as_slice()
            .iter()
            .all(|cell| cell.as_deref() == Some(""))
    );
    assert_eq!(reader.count()?, 3);
    for result in [
        reader.result_set(),
        reader.sorted(|_, _| std::cmp::Ordering::Equal),
        reader.select(&[0.into()]),
        reader.select_all_except(&[0.into()]),
        reader.chunk_by(2)?.next().unwrap(),
    ] {
        limit(result.unwrap_err(), LimitKind::MaterializedBytes, budget);
    }
    assert!(matches!(
        Buffer::from_reader(&reader),
        Err(CsvError::LimitExceeded {
            kind: LimitKind::MaterializedBytes,
            ..
        })
    ));
    let mut buffer = Buffer::with_limits(Vec::new(), limits)?;
    let fields = vec![Some(String::new()); 16];
    buffer.insert(fields.clone())?;
    limit(
        buffer.insert(fields).unwrap_err(),
        LimitKind::MaterializedBytes,
        budget,
    );
    assert_eq!(buffer.len(), 1);
    Ok(())
}

#[test]
fn late_header_bounds_buffered_prefix() -> laravel_rust_csv_core::Result<()> {
    let csv = b",,,,,,,\n,,,,,,,\nname\n";
    let maximum = size_of::<laravel_rust_csv_core::Record>() + 8 * size_of::<Option<String>>();
    let reader = Reader::from_reader(Cursor::new(csv))
        .header_offset(Some(2))?
        .limits(Limits::strict().with_max_materialized_bytes(maximum));
    limit(
        reader.header().unwrap_err(),
        LimitKind::MaterializedBytes,
        maximum,
    );
    Ok(())
}

#[test]
fn reader_matching_shares_budget_across_jagged_projections() -> laravel_rust_csv_core::Result<()> {
    let data = format!("{}\n{}", ",".repeat(15), "x\n".repeat(12));
    let maximum = 3_500;
    let reader = Reader::from_str(&data).limits(Limits::strict().with_max_materialized_bytes(maximum));
    let selection = "cell=2,1-7,16;8,1-13,16";
    assert!(reader.matching("cell=2,1-7,16").is_ok());
    assert!(reader.matching("cell=8,1-13,16").is_ok());
    limit(
        reader.matching(selection).unwrap_err(),
        LimitKind::MaterializedBytes,
        maximum,
    );
    assert_eq!(reader.matching_first(selection)?.unwrap().len(), 6);
    assert_eq!(
        reader.matching_first_or_fail(selection)?.records()[0].keys()[15],
        "15"
    );

    let table = reader.result_set()?;
    let columns: Vec<_> = (0..16).map(ColumnRef::Index).collect();
    limit(
        table.select(&columns).unwrap_err(),
        LimitKind::MaterializedBytes,
        maximum,
    );
    Ok(())
}

#[test]
fn transcoding_stops_at_output_limit_for_latin1_and_unicode_boms() -> laravel_rust_csv_core::Result<()> {
    let limits = Limits::strict().with_max_output_bytes(3);
    let latin = CharsetConverter::new("ISO-8859-1", "UTF-8")?;
    limit(
        latin
            .convert_stream_with_limits(Cursor::new([0xe9; 2]), limits, false)
            .unwrap_err(),
        LimitKind::OutputBytes,
        3,
    );
    for bom in [Bom::Utf16Le, Bom::Utf16Be, Bom::Utf32Le, Bom::Utf32Be] {
        let converter = CharsetConverter::new("UTF-8", bom.encoding())?;
        let mut bytes = bom.as_bytes().to_vec();
        bytes.extend(converter.convert("éA".as_bytes())?);
        assert_eq!(
            latin.convert_skipping_bom_with_limits(&bytes, limits)?,
            "éA".as_bytes()
        );
        bytes.extend(converter.convert(b"B")?);
        limit(
            latin
                .convert_skipping_bom_with_limits(&bytes, limits)
                .unwrap_err(),
            LimitKind::OutputBytes,
            3,
        );
    }
    // A surrogate pair crossing the 8 KiB input chunk must decode as one scalar.
    let encode = CharsetConverter::new("UTF-8", "UTF-16LE")?;
    let text = format!("{}😀", "a".repeat(4095));
    let bytes = encode.convert(text.as_bytes())?;
    let decode = CharsetConverter::new("UTF-16LE", "UTF-8")?;
    assert_eq!(decode.convert(&bytes)?, text.as_bytes());
    Ok(())
}

#[test]
fn strict_formula_escapes_full_width_and_accepts_unicode_triggers() -> laravel_rust_csv_core::Result<()> {
    let escape = EscapeFormula::strict().with_special_chars(["※"])?;
    for value in ["＝1+1", "＋1", "－1", "＠SUM", "\u{feff} \t＝1", "※custom"] {
        let guarded = escape.escape_cell(value);
        assert_eq!(guarded, format!("'{value}"));
        assert_eq!(escape.unescape_cell(&guarded), value);
    }
    assert!(EscapeFormula::new().with_special_chars(["※"]).is_err());
    assert!(escape.with_special_chars(["a※"]).is_err());
    Ok(())
}

#[test]
fn writer_flushes_on_threshold_and_after_insert_all() -> laravel_rust_csv_core::Result<()> {
    #[derive(Default)]
    struct Sink {
        bytes: usize,
        flush_at: Vec<usize>,
    }

    impl io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flush_at.push(self.bytes);
            Ok(())
        }
    }

    let mut sink = Sink::default();
    let mut writer = Writer::new(&mut sink).flush_threshold(Some(2))?;
    writer.insert_all((0..5).map(|_| [Some("a".to_owned())]))?;
    assert_eq!(sink.flush_at, [4, 8, 10]);
    Ok(())
}

#[test]
fn buffer_truncate_empties_all_rows() -> laravel_rust_csv_core::Result<()> {
    let mut buffer = Buffer::from_reader(&Reader::from_str("a,b\n1,2\n3,4\n").header_offset(Some(0))?)?;
    assert_eq!(buffer.len(), 2);
    buffer.truncate();
    assert_eq!(buffer.len(), 0);
    assert!(buffer.is_empty());
    assert_eq!(buffer.records().count(), 0);
    assert_eq!(buffer.header(), ["a", "b"]);
    assert_eq!(buffer.insert(vec![Some("5".to_owned()), None])?, 0);
    Ok(())
}

#[test]
fn reader_prepends_non_utf8_boms_in_bytes_and_chunks() -> laravel_rust_csv_core::Result<()> {
    for bom in [Bom::Utf16Le, Bom::Utf16Be, Bom::Utf32Le, Bom::Utf32Be] {
        let reader = Reader::from_str("\u{feff}a,b\n").output_bom(Some(bom));
        assert_eq!(reader.to_bytes()?, [bom.as_bytes(), b"a,b\n"].concat());
        let chunks = reader
            .chunk(3)?
            .collect::<laravel_rust_csv_core::Result<Vec<_>>>()?;
        assert_eq!(chunks, [bom.as_bytes(), b"a,b", b"\n"]);
    }
    Ok(())
}

#[test]
fn statement_orders_with_custom_comparator_and_column_tiebreaker() -> laravel_rust_csv_core::Result<()> {
    let reader = Reader::from_reader(Cursor::new(b"b,xx\nc,x\na,xx\nd,xxx\n"));
    let result = Statement::new()
        .order_by_comparator(|a, b| a.get(1).map(str::len).cmp(&b.get(1).map(str::len)))
        .order_by_asc(0)
        .process(&reader)?;
    assert_eq!(
        result.records().iter().map(|row| row.get(0)).collect::<Vec<_>>(),
        [Some("c"), Some("a"), Some("b"), Some("d")]
    );
    Ok(())
}

#[test]
fn narrowed_rows_and_buffer_spare_capacity_are_compacted_and_charged() -> laravel_rust_csv_core::Result<()> {
    // Wide 200-column row narrowed to a 1-column header must compact its Vec capacity.
    let wide_row = (0..200).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let input = format!("id\n{wide_row}\n");
    let reader = Reader::from_str(&input).escape(None).header_offset(Some(0))?;
    let row = reader.first()?.unwrap();
    let fields = row.into_fields();
    assert_eq!(fields.len(), 1);
    assert!(
        fields.capacity() <= 1,
        "expected compacted field capacity, got {}",
        fields.capacity()
    );

    // A Buffer row passed with huge spare Vec and String capacity must compact before charging.
    let mut spare_string = String::with_capacity(16_384);
    spare_string.push_str("ok");
    let mut spare_fields = Vec::with_capacity(512);
    spare_fields.push(Some(spare_string));
    let mut buffer = Buffer::with_limits(
        vec!["col".to_owned()],
        Limits::strict().with_max_materialized_bytes(256),
    )?;
    buffer.insert(spare_fields)?;
    let stored = buffer.records().next().unwrap().clone().into_fields();
    assert!(stored.capacity() <= 1);
    assert!(stored[0].as_ref().unwrap().capacity() <= 4);
    Ok(())
}

#[test]
fn strict_first_record_round_trips_separator_directives() {
    let guard = EscapeFormula::strict();
    for raw in [
        "sep=;",
        "SEP=,",
        "\"sep=|\"",
        "\u{feff}sep=;",
        " \u{feff}sep=\t",
        "'sep=;",
        "=SUM(A1)",
        "normal",
    ] {
        let row = vec![Some(raw.to_owned())];
        let escaped = guard.escape_first_record(row.clone());
        assert_eq!(guard.unescape_first_record(escaped), row);
    }
}
