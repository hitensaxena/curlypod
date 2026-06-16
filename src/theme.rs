use ratatui::style::Color;

/// A color palette. `accent` is the brand/highlight color, `dim` is for
/// de-emphasized text, `muted` is mid-weight text, `hi` is the selected-row bg.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub accent: Color,
    pub dim: Color,
    pub muted: Color,
    pub hi: Color,
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "Coral",
        accent: Color::Rgb(0xff, 0x7a, 0x59),
        dim: Color::Rgb(0x80, 0x80, 0x80),
        muted: Color::Rgb(0xb0, 0xb0, 0xb0),
        hi: Color::Rgb(0x2a, 0x2a, 0x2a),
    },
    Theme {
        name: "Nord",
        accent: Color::Rgb(0x88, 0xc0, 0xd0),
        dim: Color::Rgb(0x4c, 0x56, 0x6a),
        muted: Color::Rgb(0xd8, 0xde, 0xe9),
        hi: Color::Rgb(0x3b, 0x42, 0x52),
    },
    Theme {
        name: "Gruvbox",
        accent: Color::Rgb(0xfe, 0x80, 0x19),
        dim: Color::Rgb(0x92, 0x83, 0x74),
        muted: Color::Rgb(0xeb, 0xdb, 0xb2),
        hi: Color::Rgb(0x3c, 0x38, 0x36),
    },
    Theme {
        name: "Solarized",
        accent: Color::Rgb(0x26, 0x8b, 0xd2),
        dim: Color::Rgb(0x58, 0x6e, 0x75),
        muted: Color::Rgb(0x93, 0xa1, 0xa1),
        hi: Color::Rgb(0x07, 0x36, 0x42),
    },
    Theme {
        name: "Mono",
        accent: Color::Rgb(0xe0, 0xe0, 0xe0),
        dim: Color::Rgb(0x70, 0x70, 0x70),
        muted: Color::Rgb(0xa8, 0xa8, 0xa8),
        hi: Color::Rgb(0x2e, 0x2e, 0x2e),
    },
];

pub fn index_of(name: &str) -> usize {
    THEMES
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(name))
        .unwrap_or(0)
}
