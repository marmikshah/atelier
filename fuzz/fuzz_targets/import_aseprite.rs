#![no_main]

use atelier_core::document::Imported;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    if !(128..=1_048_576).contains(&input.len()) {
        return;
    }
    // Preserve the two header invariants so mutations reach chunk decoding.
    let mut bytes = input.to_vec();
    bytes[..4].copy_from_slice(&(input.len() as u32).to_le_bytes());
    bytes[4..6].copy_from_slice(&0xa5e0u16.to_le_bytes());
    if let Ok(imported) = Imported::aseprite("fuzz", &bytes) {
        imported.document.meta().validate().unwrap();
    }
});
