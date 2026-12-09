#![no_main]

use atelier_studio::dsl::{dsl_to_recipe, entries_to_dsl, parse_dsl, prune_dead_ops};
use atelier_studio::parse_journal;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() > 65_536 {
        return;
    }
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(entries) = parse_dsl(src, None)
        && !entries.is_empty()
    {
        let canonical = entries_to_dsl(&entries, true).expect("valid entries must encode to A-DSL");
        let recipe = dsl_to_recipe(&canonical, None).expect("canonical A-DSL must decode to recipe");
        let reparsed = parse_journal(&recipe).expect("decoded recipe must parse");
        assert_eq!(reparsed.entries.len(), entries.len());
        let _ = prune_dead_ops(&entries);
    }
});
