#![no_main]

use atelier_studio::Studio;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() > 262_144 {
        return;
    }
    let Ok(tmp) = tempfile::tempdir() else {
        return;
    };
    let pack_path = tmp.path().join("input.atelierpack");
    if std::fs::write(&pack_path, data).is_err() {
        return;
    }
    let studio = Studio::with_home(tmp.path().join("home"));
    let _ = studio.unpack_document(&pack_path, false);
});
