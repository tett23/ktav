#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ktav_fonts::fuzzing::catalog_index(data));
