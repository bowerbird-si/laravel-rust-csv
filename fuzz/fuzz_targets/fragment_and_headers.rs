#![no_main]

use laravel_rust_csv_core::{FragmentFinder, HttpHeaders, Limits, Reader};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(input) = std::str::from_utf8(bytes) else {
        return;
    };
    let reader = Reader::from_str("id,name\n1,Example\n2,Other\n").limits(Limits::strict());
    let _ = FragmentFinder.find_all(input, &reader);
    let _ = FragmentFinder.find_first(input, &reader);
    let _ = FragmentFinder.find_first_or_fail(input, &reader);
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
