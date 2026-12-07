// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

//! Classification of pipeline failures into user-facing errors and internal ones.
//!
//! A failed job still produces a `ResultImage` with the `error` outcome, so the
//! bot can answer the user instead of timing out. The message the user sees is
//! chosen by this module: descriptive for mistakes the user can fix (bad theme,
//! oversized frame, malformed payload), a generic text for everything else —
//! internal details stay in the generator logs, never on the wire.

/// How a job failure should be reported to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    User,
    Internal,
}

/// A pipeline error with the text appropriate for a `ResultImage::error`.
#[derive(Debug)]
pub struct RenderError {
    pub kind: FailureKind,
    message: String,
}

impl RenderError {
    /// A user-facing error: `message` is sent verbatim to the caller.
    pub fn user(message: impl Into<String>) -> Self {
        Self { kind: FailureKind::User, message: message.into() }
    }

    /// An internal error: the caller sees a generic message, the log gets `detail`.
    pub fn internal(detail: impl Into<String>) -> Self {
        Self { kind: FailureKind::Internal, message: detail.into() }
    }

    /// The text for the `error` field of the result.
    pub fn message(&self) -> &str {
        match self.kind {
            FailureKind::User => &self.message,
            FailureKind::Internal => "internal error while rendering the quote",
        }
    }
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RenderError {}

pub fn error_result(req_id: String, error: &RenderError) -> crate::proto::quote::ResultImage {
    crate::proto::quote::ResultImage {
        req_id,
        outcome: Some(crate::proto::quote::result_image::Outcome::Error(
            error.message().to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_errors_expose_their_message() {
        let e = RenderError::user("Template nope not found");
        assert_eq!(e.kind, FailureKind::User);
        assert_eq!(e.message(), "Template nope not found");
    }

    #[test]
    fn internal_errors_are_generic_to_the_caller() {
        let e = RenderError::internal("device lost: GPU exploded");
        assert_eq!(e.kind, FailureKind::Internal);
        assert_eq!(e.message(), "internal error while rendering the quote");
        // The detail survives for logging via Display.
        assert!(e.to_string().contains("GPU exploded"));
    }

    #[test]
    fn error_result_has_the_error_outcome() {
        let e = RenderError::user("bad theme");
        let result = error_result("req-1".to_owned(), &e);
        assert_eq!(result.req_id, "req-1");
        match result.outcome {
            Some(crate::proto::quote::result_image::Outcome::Error(msg)) => {
                assert_eq!(msg, "bad theme");
            }
            other => panic!("expected error outcome, got {other:?}"),
        }
    }
}
