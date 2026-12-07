// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use crate::templater::types::SteelColor;
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;
use vello::peniko::Color;
use vello::peniko::color::DynamicColor;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("hex", fn_hex);
    engine.register_fn("rgb", fn_rgb);
    engine.register_fn("rgba", fn_rgba);
}

fn fn_hex(s: String) -> Result<SteelColor, String> {
    parse_hex_color(&s)
        .map(SteelColor)
        .ok_or_else(|| format!("hex: invalid hex color \"{}\"", s))
}

fn fn_rgb(r: isize, g: isize, b: isize) -> SteelColor {
    SteelColor(Color::from_rgb8(r as u8, g as u8, b as u8).into())
}

fn fn_rgba(r: isize, g: isize, b: isize, a: isize) -> SteelColor {
    SteelColor(Color::from_rgba8(r as u8, g as u8, b as u8, a as u8).into())
}

/// Accepts `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA`, with or without the
/// `#` prefix; 3/4-digit forms expand each digit to two.
fn parse_hex_color(hex: &str) -> Option<DynamicColor> {
    let hex = hex.trim_start_matches('#');
    if !hex.is_ascii() {
        return None;
    }
    let expanded: String;
    let hex = if hex.len() == 3 || hex.len() == 4 {
        expanded = hex.chars().flat_map(|c| [c, c]).collect();
        expanded.as_str()
    } else {
        hex
    };

    if hex.len() == 6 || hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = if hex.len() == 8 {
            u8::from_str_radix(&hex[6..8], 16).ok()?
        } else {
            255
        };
        Some(Color::from_rgba8(r, g, b, a).into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_6_char_no_hash() {
        let c = parse_hex_color("FF0000").unwrap();
        assert_eq!(c, Color::from_rgba8(255, 0, 0, 255).into());
    }

    #[test]
    fn hex_6_char_with_hash() {
        let c = parse_hex_color("#00FF00").unwrap();
        assert_eq!(c, Color::from_rgba8(0, 255, 0, 255).into());
    }

    #[test]
    fn hex_8_char_with_alpha() {
        let c = parse_hex_color("#0000FF80").unwrap();
        assert_eq!(c, Color::from_rgba8(0, 0, 255, 128).into());
    }

    #[test]
    fn hex_8_char_no_hash() {
        let c = parse_hex_color("AABBCCDD").unwrap();
        assert_eq!(c, Color::from_rgba8(0xAA, 0xBB, 0xCC, 0xDD).into());
    }

    #[test]
    fn hex_invalid_too_short() {
        assert!(parse_hex_color("FF").is_none());
    }

    #[test]
    fn hex_invalid_too_long() {
        assert!(parse_hex_color("AABBCCDDEEFF").is_none());
    }

    #[test]
    fn hex_invalid_chars() {
        assert!(parse_hex_color("ZZZZZZ").is_none());
    }

    #[test]
    fn hex_empty() {
        assert!(parse_hex_color("").is_none());
    }

    #[test]
    fn hex_case_insensitive() {
        let upper = parse_hex_color("AABB00").unwrap();
        let lower = parse_hex_color("aabb00").unwrap();
        assert_eq!(upper, lower);
    }

    #[test]
    fn hex_3_char_expands() {
        assert_eq!(
            parse_hex_color("#f80").unwrap(),
            Color::from_rgba8(0xFF, 0x88, 0x00, 255).into()
        );
    }

    #[test]
    fn rgb_creates_color() {
        let c = fn_rgb(255, 128, 0);
        assert_eq!(c.0, Color::from_rgb8(255, 128, 0).into());
    }

    #[test]
    fn rgba_creates_color() {
        let c = fn_rgba(10, 20, 30, 128);
        assert_eq!(c.0, Color::from_rgba8(10, 20, 30, 128).into());
    }

    #[test]
    fn fn_hex_valid() {
        let c = fn_hex("#FF0000".to_string()).unwrap();
        assert_eq!(c.0, Color::from_rgba8(255, 0, 0, 255).into());
    }

    #[test]
    fn fn_hex_invalid() {
        let err = fn_hex("ZZZ".to_string());
        assert!(err.is_err());
    }
}
