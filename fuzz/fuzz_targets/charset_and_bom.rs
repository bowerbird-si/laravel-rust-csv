#![no_main]

use laravel_rust_csv_core::{Bom, CharsetConverter, Limits};
use libfuzzer_sys::fuzz_target;
use std::io::Cursor;

fuzz_target!(|bytes: &[u8]| {
    if let Some(bom) = Bom::try_from_sequence(bytes) {
        assert!(bytes.starts_with(bom.as_bytes()));
        assert_eq!(Bom::from_encoding(bom.encoding()).ok(), Some(bom));
    }
    let maximum = bytes.first().map_or(0, |byte| usize::from(*byte % 32));
    let limits = Limits::strict().with_max_output_bytes(maximum);
    for label in [
        "UTF-8",
        "UTF-16LE",
        "UTF-16BE",
        "UTF-32LE",
        "UTF-32BE",
        "ISO-8859-1",
        "Windows-1252",
    ] {
        let converter = CharsetConverter::new(label, "UTF-8").unwrap();
        for skip_bom in [false, true] {
            if let Ok(decoded) = converter.convert_stream_with_limits(Cursor::new(bytes), limits, skip_bom) {
                assert!(decoded.len() <= maximum);
                assert!(std::str::from_utf8(&decoded).is_ok());
            }
        }
    }
});
