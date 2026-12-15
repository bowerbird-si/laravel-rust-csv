#![no_main]

use laravel_rust_csv_core::{EscapeFormula, Limits, Quoting, Reader, Writer};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(input) = std::str::from_utf8(bytes) else {
        return;
    };
    let default = EscapeFormula::new();
    assert_eq!(default.unescape_cell(&default.escape_cell(input)), input);
    let strict = EscapeFormula::strict();
    let escaped = strict.escape_cell(input);
    assert_eq!(strict.unescape_cell(&escaped), input);
    assert!(!escaped.starts_with(['=', '+', '-', '@', '\r', '\n', '\t', '\x0b', '\x0c']));
    assert!(
        !escaped
            .trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n', '\x0b', '\x0c'])
            .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
    );
    for delimiter in [b',', b';', b'\t'] {
        let limits = Limits::strict();
        let mut writer = Writer::new(Vec::new())
            .delimiter([delimiter])
            .unwrap()
            .escape(None)
            .unwrap()
            .quoting(Quoting::All)
            .unwrap()
            .limits(limits)
            .formula_escaper(strict.clone());
        let first = vec![Some(input.to_owned())];
        let second = vec![Some(input.to_owned()), Some("value".to_owned())];
        if writer.insert_one(&first).is_err() || writer.insert_one(&second).is_err() {
            continue;
        }
        let reader = Reader::from_bytes(writer.into_inner().unwrap())
            .delimiter([delimiter])
            .unwrap()
            .escape(None);
        let mut rows = reader.records().unwrap();
        let read_first = rows.next().unwrap().unwrap().into_fields();
        assert_eq!(read_first, strict.escape_first_record(first.clone()));
        assert_eq!(strict.unescape_first_record(read_first.clone()), first);
        let ignorable = ['\u{feff}', ' ', '\t', '\r', '\n', '\x0b', '\x0c'];
        let trimmed = read_first[0].as_deref().unwrap().trim_start_matches(ignorable);
        let trimmed = trimmed
            .strip_prefix('"')
            .unwrap_or(trimmed)
            .trim_start_matches(ignorable);
        assert!(
            !trimmed
                .as_bytes()
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"sep="))
        );
        let read_second = rows.next().unwrap().unwrap().into_fields();
        assert_eq!(strict.unescape_record(read_second), second);
        assert!(rows.next().is_none());
    }
});
