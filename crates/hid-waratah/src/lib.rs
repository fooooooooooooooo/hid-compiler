//! compile Waratah report descriptors from TOML or JSON
//!
//! sibling sections follow input order
//! use JSON arrays of objects for TOML arrays of tables
//! use `items` with single-key objects to interleave section types instead of grouping by key

use hid::catalog::Context;
use hid::model::Descriptor;
use toml_parser::Source;
use toml_parser::parser::{RecursionGuard, parse_document};

pub use self::document::Document;

pub mod document;
mod lower;
mod serde;
mod units;

const MAX_BYTES: usize = 4 * 1024 * 1024;
// cap both inline nesting and dotted paths before TOML constructs its document tree
const MAX_TOML_DEPTH: u32 = 24;

/// error reading or converting a Waratah document
#[derive(Debug, thiserror::Error)]
pub enum Error {
  #[error(transparent)]
  Parse(#[from] ParseError),
  #[error(transparent)]
  Conversion(#[from] ConversionError),
}

impl Error {
  /// whether conversion hit an unsupported Waratah feature
  pub fn is_unsupported(&self) -> bool {
    matches!(self, Self::Conversion(ConversionError::Unsupported(_)))
  }
}

/// syntax, shape, scalar type, or parser boundary error
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
  #[error("waratah document exceeds the 4 MiB input limit")]
  InputTooLarge,
  #[error("{message} at TOML byte {offset}")]
  TomlSyntax { message: String, offset: usize },
  #[error(transparent)]
  Toml(#[from] toml::de::Error),
  #[error(transparent)]
  Json(#[from] serde_json::Error),
}

/// error converting a typed Waratah document to a validated descriptor
#[derive(Debug, thiserror::Error)]
pub enum ConversionError {
  #[error("{0}")]
  Invalid(String),
  #[error("{0}")]
  Unsupported(String),
  #[error("usage `{usage}` is not allowed in {}", .context.name())]
  IncompatibleUsageKind { usage: String, context: Context },
  #[error(transparent)]
  Build(#[from] hid::BuildError),
}

impl ConversionError {
  fn invalid(message: impl Into<String>) -> Self {
    Self::Invalid(message.into())
  }

  fn expected(key: &str, expected: &str) -> Self {
    Self::invalid(format!("expected {expected} for `{key}`"))
  }
}

impl Document<true> {
  /// read a typed document from bounded TOML input
  pub fn from_toml(source: &str) -> Result<Self, ParseError> {
    check_length(source)?;

    {
      // apply a tighter parser guard because TOML deserialization does not expose a depth setting
      let tokens = Source::new(source).lex().into_vec();
      let mut error = None;
      parse_document(&tokens, &mut RecursionGuard::new(&mut (), MAX_TOML_DEPTH), &mut error);

      if let Some(error) = error {
        return Err(ParseError::TomlSyntax {
          message: error.description().to_owned(),
          offset: error.unexpected().or_else(|| error.context()).map_or(0, |span| span.start()),
        });
      }
    }

    Ok(toml::from_str(source)?)
  }
}

impl Document {
  /// read a typed document from bounded JSON input
  pub fn from_json(source: &str) -> Result<Self, ParseError> {
    check_length(source)?;

    Ok(serde_json::from_str(source)?)
  }
}

/// compile a Waratah TOML descriptor
pub fn parse_toml(source: &str) -> Result<Descriptor, Error> {
  Ok(Document::from_toml(source)?.try_into()?)
}

/// compile a Waratah JSON descriptor
pub fn parse_json(source: &str) -> Result<Descriptor, Error> {
  Ok(Document::from_json(source)?.try_into()?)
}

fn check_length(source: &str) -> Result<(), ParseError> {
  if source.len() > MAX_BYTES {
    return Err(ParseError::InputTooLarge);
  }

  Ok(())
}
