#[path = "support/adr0040_export.rs"]
#[allow(dead_code)]
mod adr0040_export;
#[path = "support/color_faces.rs"]
mod color_faces;
#[path = "support/edit_faces.rs"]
mod edit_faces;
#[path = "support/layout_faces.rs"]
mod layout_faces;
#[path = "support/sofel_reader.rs"]
mod sofel_reader;

#[path = "compose_suite/compose.rs"]
mod compose;
#[path = "compose_suite/compose_cff.rs"]
mod compose_cff;
#[path = "compose_suite/compose_color.rs"]
mod compose_color;
#[path = "compose_suite/compose_emoji.rs"]
mod compose_emoji;
#[path = "compose_suite/compose_gsub.rs"]
mod compose_gsub;
#[path = "compose_suite/compose_identity.rs"]
mod compose_identity;
#[path = "compose_suite/compose_layout.rs"]
mod compose_layout;
#[path = "compose_suite/compose_ttf.rs"]
mod compose_ttf;
#[path = "compose_suite/glyph_edit.rs"]
mod glyph_edit;
#[path = "compose_suite/glyph_variants.rs"]
mod glyph_variants;
#[path = "compose_suite/max_context.rs"]
mod max_context;
#[path = "compose_suite/slop_fonts.rs"]
mod slop_fonts;
#[path = "compose_suite/svg_contextual.rs"]
mod svg_contextual;
#[path = "compose_suite/svg_font_build.rs"]
mod svg_font_build;
#[path = "compose_suite/svg_kerning.rs"]
mod svg_kerning;
#[path = "compose_suite/variable_font.rs"]
mod variable_font;

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[path = "compose_suite/variable_layout.rs"]
mod variable_layout;
#[path = "compose_suite/word_ligatures.rs"]
mod word_ligatures;
