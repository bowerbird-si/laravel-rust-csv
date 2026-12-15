#![no_main]

use laravel_rust_csv_core::{FragmentFinder, HttpHeaders, Limits, Reader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(input) = std::str::from_utf8(bytes) else {
        return;
    };
    let (expression, jagged) = input.split_once('\n').unwrap_or((input, ""));
    let data = format!(",,,,,,,,,,,,,,,\nx\ny,z\n{jagged}");
    let limits = Limits::strict().with_max_materialized_bytes(1600);
    let reader = Reader::from_str(&data).limits(limits);
    let finder = FragmentFinder;
    let _ = finder.find_all(expression, &reader);
    let _ = finder.find_first(expression, &reader);
    let _ = finder.find_first_or_fail(expression, &reader);
    for result in [
        HttpHeaders::for_file_download(input, "text/csv"),
        HttpHeaders::for_file_download("report.csv", input),
    ] {
        if let Ok(headers) = result {
            for (name, value) in headers {
                assert!(!name.contains(['\r', '\n', '\0']));
                assert!(!value.contains(['\r', '\n', '\0']));
            }
        }
    }
});
