// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;
use steel::rerrs::ErrorKind;
use steel::rvals::Custom;
use steel::{SteelErr, SteelVal};

#[derive(Clone)]
pub struct SteelImage { data: Arc<[u8]> }
impl Custom for SteelImage {}

impl SteelImage {
    pub fn new(data: Arc<[u8]>) -> Self {
        Self { data }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    pub fn from_steelval(steelval: SteelVal) -> Result<SteelImage, SteelErr> {
        let b = match steelval {
            SteelVal::Custom(b) => b,
            _ => return Err(SteelErr::new(
                ErrorKind::TypeMismatch,
                format!("Type mismatch of steel val: {:?}", steelval)
            )),
        };

        let guard = b.borrow();

        guard.as_any_ref()
            .downcast_ref::<SteelImage>()
            .cloned()
            .ok_or_else(|| {
                SteelErr::new(
                    ErrorKind::TypeMismatch,
                format!("Type mismatch: expected SteelImage, found: {}", guard.name()
                ))
            })
    }
}