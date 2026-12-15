#![no_main]

use laravel_rust_csv_core::{CsvError, Limits, Reader};
use libfuzzer_sys::fuzz_target;
use std::io::{BufReader, Cursor};

fuzz_target!(|input: &[u8]| {
    let Some((&config, bytes)) = input.split_first() else {
        return;
    };
    let limits = Limits::strict();
    let reader = Reader::from_reader(BufReader::with_capacity(
        1 + usize::from(config % 17),
        Cursor::new(bytes),
    ))
    .limits(limits)
    .delimiter([[b',', b';', b'\t', b'|'][usize::from(config & 3)]])
    .unwrap()
    .enclosure([if config & 4 == 0 { b'"' } else { b'\'' }])
    .unwrap()
    .escape(if config & 8 == 0 { Some(b'\\') } else { None })
    .header_offset((config & 16 != 0).then_some(isize::from(config % 4)))
    .unwrap();
    let reader = if config & 32 != 0 {
        reader.include_empty_records()
    } else {
        reader
    };
    let Ok(records) = reader.records() else { return };
    for result in records {
        match result {
            Ok(row) => {
                assert!(row.offset() < limits.max_records);
                assert!(row.as_slice().len() <= limits.max_fields_per_record);
                assert!(
                    row.as_slice()
                        .iter()
                        .flatten()
                        .all(|cell| cell.len() <= limits.max_field_bytes)
                );
                assert!(
                    row.as_slice().iter().flatten().map(String::len).sum::<usize>()
                        <= limits.max_record_bytes
                );
            }
            Err(CsvError::LimitExceeded { limit, .. }) => {
                assert!(limit <= limits.max_input_bytes);
                break;
            }
            Err(_) => break,
        }
    }
});
