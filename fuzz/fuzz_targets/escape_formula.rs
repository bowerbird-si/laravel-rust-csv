#![no_main]

use laravel_rust_csv_core::EscapeFormula;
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
            .starts_with(['=', '+', '-', '@'])
    );
});
