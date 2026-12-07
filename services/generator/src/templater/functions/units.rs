// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use crate::templater::types::{SchemeDimension, SchemeNumber};
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("px", fn_px);
    engine.register_fn("pt", fn_pt);
    engine.register_fn("min-content", fn_min_content);
    engine.register_fn("max-content", fn_max_content);
    engine.register_fn("fit-content", fn_fit_content);
    engine.register_fn("stretch", fn_stretch);
    engine.register_fn("pct", fn_pct);
    engine.register_fn("auto", fn_auto);
}

fn fn_px(v: SchemeNumber) -> SchemeDimension {
    SchemeDimension::Length(v.0 as f32)
}

fn fn_pt(v: SchemeNumber) -> SchemeDimension {
    SchemeDimension::Length((v.0 * 1.333333) as f32)
}

fn fn_min_content() -> SchemeDimension {
    SchemeDimension::MinContent
}

fn fn_max_content() -> SchemeDimension {
    SchemeDimension::MaxContent
}

fn fn_fit_content() -> SchemeDimension {
    SchemeDimension::FitContent
}

fn fn_stretch() -> SchemeDimension {
    SchemeDimension::Stretch
}

fn fn_pct(v: SchemeNumber) -> SchemeDimension {
    SchemeDimension::Percent(v.0 as f32 / 100.0)
}

fn fn_auto() -> SchemeDimension {
    SchemeDimension::Auto
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templater::functions::helpers::test_support::{epsilon, steel_num};

    #[test]
    fn px_converts() {
        let d = fn_px(steel_num(100.0));
        assert!(matches!(d, SchemeDimension::Length(v) if (v - 100.0).abs() < 0.01));
    }

    #[test]
    fn px_zero() {
        let d = fn_px(steel_num(0.0));
        assert!(matches!(d, SchemeDimension::Length(v) if v == 0.0));
    }

    #[test]
    fn pt_converts() {
        let d = fn_pt(steel_num(12.0));
        match d {
            SchemeDimension::Length(v) => assert!((v - 16.0).abs() < 0.01, "12pt = {}px", v),
            _ => panic!("Expected Length"),
        }
    }

    #[test]
    fn pct_converts() {
        let d = fn_pct(steel_num(50.0));
        assert!(matches!(d, SchemeDimension::Percent(v) if (v - 0.5).abs() < epsilon()));
    }

    #[test]
    fn pct_100() {
        let d = fn_pct(steel_num(100.0));
        assert!(matches!(d, SchemeDimension::Percent(v) if (v - 1.0).abs() < epsilon()));
    }

    #[test]
    fn auto_dim() {
        let d = fn_auto();
        assert!(matches!(d, SchemeDimension::Auto));
    }
}
