//! Entry 43: the design tokens that Watershed text uses have enough
//! contrast, in the light and the dark scheme.
#![allow(clippy::expect_used, reason = "tests")]

use autumn_ui::tokens::inspect::{self, Scheme};

/// WCAG AA for normal text.
const AA: f64 = 4.5;

/// Each text colour in `watershed.css`, with the background it sits on.
const PAIRS: &[(&str, &str)] = &[
    ("--text", "--bg"),
    ("--text", "--surface"),
    ("--text-muted", "--bg"),
    ("--text-muted", "--surface"),
    ("--success-text", "--surface"),
    ("--warning-text", "--surface"),
    ("--danger", "--surface"),
    ("--info", "--surface"),
];

fn contrast(fg: &str, bg: &str, scheme: Scheme) -> f64 {
    let fg = inspect::color(fg, scheme).expect("foreground token");
    let bg = inspect::color(bg, scheme).expect("background token");
    inspect::contrast(&fg, &bg)
}

#[test]
fn every_text_colour_passes_aa_in_both_schemes() {
    let mut low = Vec::new();
    for scheme in Scheme::BOTH {
        for (fg, bg) in PAIRS {
            let ratio = contrast(fg, bg, scheme);
            if ratio < AA {
                low.push(format!("{fg} on {bg} ({scheme:?}): {ratio:.2}"));
            }
        }
    }
    assert!(low.is_empty(), "below {AA}: {low:?}");
}

/// Boundary: a colour on itself is 1.0, and text that is not a colour
/// counts as no contrast.
#[test]
fn contrast_has_the_expected_bounds() {
    assert!((inspect::contrast("#000000", "#ffffff") - 21.0).abs() < 0.01);
    assert!((inspect::contrast("#777777", "#777777") - 1.0).abs() < f64::EPSILON);
    assert!((inspect::contrast("red", "#ffffff") - 1.0).abs() < f64::EPSILON);
    assert!(inspect::color("--no-such-token", Scheme::Light).is_none());
}
