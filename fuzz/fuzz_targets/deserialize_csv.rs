#![no_main]

use laravel_rust_csv_core::{Limits, Reader};
use libfuzzer_sys::fuzz_target;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
enum Category {
    Active,
    Archived,
}

#[derive(Deserialize)]
struct Row {
    label: String,
    count: i64,
    price: f64,
    available: bool,
    category: Category,
    note: Option<String>,
}

fuzz_target!(|bytes: &[u8]| {
    let limits = Limits::strict().with_max_input_bytes(4096);
    let reader = Reader::from_bytes(bytes)
        .escape(None)
        .limits(limits)
        .header_offset(Some(0))
        .unwrap();
    if let Ok(rows) = reader.deserialize_records::<Row>() {
        for row in rows.flatten() {
            assert!(row.label.len() <= limits.max_field_bytes);
            assert!(
                row.note
                    .as_ref()
                    .is_none_or(|note| note.len() <= limits.max_field_bytes)
            );
            std::hint::black_box((row.count, row.price, row.available, row.category));
        }
    }

    type Tuple = (String, i64, f64, bool, Category, Option<String>);
    let reader = reader.header_offset(None).unwrap();
    if let Ok(rows) = reader.deserialize_records::<Tuple>() {
        for row in rows.flatten() {
            std::hint::black_box(row);
        }
    }
});
