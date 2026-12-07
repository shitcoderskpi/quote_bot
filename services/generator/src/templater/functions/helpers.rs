// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use std::borrow::Cow;
use smallvec::SmallVec;
use steel::rerrs::ErrorKind;
use steel::rvals::SteelVal;
use steel::SteelErr;

/// Extracts a symbol or string as `&str`, for keyword-like DSL arguments
/// such as `(direction 'row)` or `(align "center")`.
pub(super) fn symbol_str<'a>(val: &'a SteelVal, fn_name: &str) -> Result<Cow<'a, str>, SteelErr> {
    match val {
        SteelVal::SymbolV(s) => Ok(Cow::Borrowed(s.as_str())),
        SteelVal::StringV(s) => Ok(Cow::Borrowed(s.as_str())),
        _ => Err(SteelErr::new(
            ErrorKind::BadSyntax,
            format!("{}: expected a symbol (e.g., 'row), got {:?}", fn_name, val)
        )),
    }
}

/// Flattens a rest-argument list into a slice of references. Void and `'()`
/// count as empty lists, so `(fn)` and `(fn '())` are the same call.
pub(crate) fn steel_list_to_vec(val: &SteelVal) -> Result<SmallVec<[&SteelVal; 8]>, SteelErr> {
    match val {
        SteelVal::ListV(l) => Ok(l.iter().collect()),
        SteelVal::Void => Ok(SmallVec::new()),
        _ => {
            if is_void_or_empty(val) {
                Ok(SmallVec::new())
            } else {
                Err(SteelErr::new(
                    ErrorKind::BadSyntax,
                    format!("expected a list, got {:?}", val)
                ))
            }
        }
    }
}

/// Like `steel_list_to_vec(...).first()`, but without building the Vec —
/// for call sites that only ever look at the head of the list.
pub(super) fn steel_list_first(val: &SteelVal) -> Result<Option<&SteelVal>, SteelErr> {
    match val {
        SteelVal::ListV(l) => Ok(l.iter().next()),
        SteelVal::Void => Ok(None),
        _ => {
            if is_void_or_empty(val) {
                Ok(None)
            } else {
                Err(SteelErr::new(
                    ErrorKind::BadSyntax,
                    format!("expected a list, got {:?}", val)
                ))
            }
        }
    }
}

pub(super) fn is_void_or_empty(val: &SteelVal) -> bool {
    matches!(val, SteelVal::Void)
        || matches!(val, SteelVal::ListV(l) if l.is_empty())
        || matches!(val, SteelVal::BoolV(false))
}

#[cfg(test)]
pub(super) mod test_support {
    use crate::templater::types::{SchemeDimension, SchemeNumber};
    use steel::rvals::{IntoSteelVal, SteelVal};

    pub(crate) fn epsilon() -> f32 {
        0.0001
    }

    pub(crate) fn make_steel_list(items: Vec<SteelVal>) -> SteelVal {
        SteelVal::ListV(items.into_iter().collect())
    }

    pub(crate) fn steel_dim(px: f64) -> SteelVal {
        SchemeDimension::Length(px as f32).into_steelval().unwrap()
    }

    pub(crate) fn steel_num(v: f64) -> SchemeNumber {
        SchemeNumber(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn void_is_void_or_empty() {
        assert!(is_void_or_empty(&SteelVal::Void));
    }

    #[test]
    fn false_is_void_or_empty() {
        assert!(is_void_or_empty(&SteelVal::BoolV(false)));
    }

    #[test]
    fn true_is_not_void_or_empty() {
        assert!(!is_void_or_empty(&SteelVal::BoolV(true)));
    }

    #[test]
    fn int_is_not_void_or_empty() {
        assert!(!is_void_or_empty(&SteelVal::IntV(42)));
    }

    #[test]
    fn symbol_str_from_symbol() {
        let val = SteelVal::SymbolV("test".into());
        assert_eq!(symbol_str(&val, "fn").unwrap(), "test");
    }

    #[test]
    fn symbol_str_from_string() {
        let val = SteelVal::StringV("test".into());
        assert_eq!(symbol_str(&val, "fn").unwrap(), "test");
    }

    #[test]
    fn symbol_str_error() {
        let val = SteelVal::IntV(42);
        assert!(symbol_str(&val, "fn").is_err());
    }

    #[test]
    fn steel_list_to_vec_from_list() {
        let list = test_support::make_steel_list(vec![SteelVal::IntV(1), SteelVal::IntV(2)]);
        let result = steel_list_to_vec(&list).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn steel_list_to_vec_from_void() {
        let result = steel_list_to_vec(&SteelVal::Void).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn steel_list_to_vec_error() {
        let val = SteelVal::IntV(42);
        assert!(steel_list_to_vec(&val).is_err());
    }

    #[test]
    fn steel_list_to_vec_from_false() {
        let result = steel_list_to_vec(&SteelVal::BoolV(false)).unwrap();
        assert!(result.is_empty());
    }
}
