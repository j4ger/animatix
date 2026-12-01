//! `EvalError` trait implementations: display, std error, and lowering conversion.

use std::fmt;

use super::EvalError;

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EvalError::UndefinedVariable(v) => write!(f, "Undefined variable: {}", v),
            EvalError::TypeMismatch(e) => write!(f, "Type mismatch: {}", e),
            EvalError::Message(message) => f.write_str(message),
            EvalError::StringInColor => {
                write!(f, "Expected a color value, got Str. Use hex_color(...) for fixed colors.")
            },
            EvalError::ColorChannelOutOfRange {
                constructor,
                channel,
                value,
            } => write!(
                f,
                "{constructor} channel {channel} must be between 0 and 1, got {value}. \
                 For byte channels, divide by 255 or use hex_color(...) for fixed colors."
            ),
            EvalError::NotCallable(n) => write!(f, "Not callable: {}", n),
            EvalError::UnsupportedMethod(name) => {
                write!(f, "Unsupported runtime method call: {}", name)
            },
            EvalError::UnsupportedIndex => {
                write!(f, "Unsupported runtime index expression")
            },
            EvalError::InvalidActorIndex(value) => {
                write!(f, "actor array index must be a non-negative integer, got {value}")
            },
            EvalError::ModifierAssignment { cause, .. } => cause.fmt(f),
            EvalError::UnsupportedConstruct(name) => {
                write!(f, "Unsupported runtime construct expression: {}", name)
            },
        }
    }
}

impl std::error::Error for EvalError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ModifierAssignment { cause, .. } => Some(cause.as_ref()),
            _ => None,
        }
    }
}

impl EvalError {
    pub(crate) fn at_modifier_assignment(self, label: &str, property: &str) -> Self {
        Self::ModifierAssignment {
            subject: format!("{label}.{property}"),
            cause: Box::new(self),
        }
    }
}

impl From<crate::timeline::modifier_runtime::ir::IrLowerError> for EvalError {
    fn from(err: crate::timeline::modifier_runtime::ir::IrLowerError) -> Self {
        EvalError::UnsupportedConstruct(err.to_string())
    }
}
