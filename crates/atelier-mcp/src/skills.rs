//! Bundled pixel-art workflow guides shared by CLI `atelier skills` and MCP
//! Prompts/Resources.

/// One skill: typed metadata plus a pure-prose markdown body (no frontmatter).
pub struct Skill {
    /// The agent skill name, e.g. `atelier-sprite`.
    pub name: &'static str,
    /// The short selector used on the command line, e.g. `sprite`.
    pub short: &'static str,
    /// Human-readable title for MCP Prompts/Resources.
    pub title: &'static str,
    /// One-line summary — the `SKILL.md` frontmatter `description`.
    pub description: &'static str,
    /// The markdown body, authored in `skills/<short>.md`.
    pub body: &'static str,
}

pub const SPRITE: Skill = Skill {
    name: "atelier-sprite",
    short: "sprite",
    title: "Atelier Sprite Workflow",
    description: "Draw a single pixel-art subject — a character, creature, vehicle, prop, item or effect — as a layered, optionally animated atelier document. Use when asked to make a sprite, icon, or any one discrete object, still or animated. Builds it in parts on separate layers, looks at every pass, and fixes the specific thing that is wrong rather than redrawing. Driven through the atelier CLI (`atelier apply` / `atelier call`) or over MCP (`doc_apply`). For backgrounds and full scenes use atelier-scene; for bitmap TrueType fonts use atelier-font; to judge finished art use atelier-review.",
    body: include_str!("../skills/sprite.md"),
};

pub const SCENE: Skill = Skill {
    name: "atelier-scene",
    short: "scene",
    title: "Atelier Scene Workflow",
    description: "Draw a whole pixel-art picture — a background, environment, interior, landscape or composed scene — as a layered atelier document. Use when the subject is a place rather than an object, or when several elements must read together as one image. Builds it in depth bands on separate layers, looks at every pass, and fixes one band at a time rather than repainting the frame. Driven through the atelier CLI (`atelier apply` / `atelier call`) or over MCP (`doc_apply`). For a single object use atelier-sprite; to judge finished art use atelier-review.",
    body: include_str!("../skills/scene.md"),
};

pub const REVIEW: Skill = Skill {
    name: "atelier-review",
    short: "review",
    title: "Atelier Art Review",
    description: "Review finished or in-progress pixel art in an Atelier document. Use it to measure a sprite, scene, animation, or document set and propose a localized fix for each finding. It is read-only by default and works through `atelier call` or MCP. Use atelier-sprite, atelier-scene, or atelier-font for creation workflows.",
    body: include_str!("../skills/review.md"),
};

pub const FONT: Skill = Skill {
    name: "atelier-font",
    short: "font",
    title: "Atelier Bitmap Font Workflow",
    description: "Design and export a pixel-art bitmap font as a crisp static TrueType (.ttf) file in Atelier. Covers glyph-atlas grid planning, hidden guide layers, binary-alpha glyph painting, `doc_font` pixel metrics (`baseline`, `ascent`, `descent`, `advance`, `bearing_x`, `.notdef` and space invariants), and `doc_export op=font`.",
    body: include_str!("../skills/font.md"),
};

#[cfg(feature = "motion")]
pub const MOTION: Skill = Skill {
    name: "atelier-motion",
    short: "motion",
    title: "Atelier Motion Workflow",
    description: "Animate pixel art with 2D keyframe interpolation in Atelier. Use `repeat.motion` in `doc_apply` to fill the frames between poses, optionally adding gravity or spring motion.",
    body: include_str!("../skills/motion.md"),
};

/// Every skill bundled in this build.
pub const ALL: &[&Skill] = &[
    &SPRITE,
    &SCENE,
    &REVIEW,
    &FONT,
    #[cfg(feature = "motion")]
    &MOTION,
];

impl Skill {
    /// Resolve a short selector (e.g. `sprite`) to a skill.
    pub fn by_short(short: &str) -> Option<&'static Skill> {
        ALL.iter().copied().find(|s| s.short == short)
    }

    /// Resolve either a full name (`atelier-sprite`) or short selector (`sprite`).
    pub fn by_name_or_short(key: &str) -> Option<&'static Skill> {
        ALL.iter()
            .copied()
            .find(|s| s.name == key || s.short == key)
    }

    /// The standard `SKILL.md`: YAML frontmatter over the prose body — the one
    /// file Claude Code, Codex, Cursor, and Gemini load from their skills dir.
    pub fn skill_md(&self) -> String {
        format!(
            "---\nname: {}\ndescription: {}\n---\n\n{}\n",
            self.name,
            self.description,
            self.body.trim()
        )
    }
}
