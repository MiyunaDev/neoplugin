use thiserror::Error;

/// Errors returned by [`crate::LegadoRuleEngine`] during rule parsing or evaluation.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RuleEngineError {
    #[error("Invalid CSS selector '{selector}': {reason}")]
    InvalidSelector { selector: String, reason: String },

    #[error("Invalid regex pattern '{pattern}': {reason}")]
    InvalidRegex { pattern: String, reason: String },

    #[error("Invalid URL '{url}': {reason}")]
    InvalidUrl { url: String, reason: String },

    #[error("Invalid rule syntax: {0}")]
    InvalidRule(String),
}
