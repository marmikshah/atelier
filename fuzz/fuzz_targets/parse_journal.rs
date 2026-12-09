#![no_main]

use atelier_studio::dsl::{dsl_to_recipe, prune_dead_ops, recipe_to_dsl};
use atelier_studio::parse_journal;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() > 65_536 {
        return;
    }
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(parsed) = parse_journal(src)
        && !parsed.torn_tail
        && !parsed.entries.is_empty()
    {
        let dsl = recipe_to_dsl(src).expect("valid recipe must encode to A-DSL");
        let round_trip = dsl_to_recipe(&dsl, None).expect("encoded A-DSL must decode");
        let reparsed = parse_journal(&round_trip).expect("round-trip recipe must parse");
        assert_eq!(reparsed.entries.len(), parsed.entries.len());
        let _ = prune_dead_ops(&parsed.entries);
    }
});
