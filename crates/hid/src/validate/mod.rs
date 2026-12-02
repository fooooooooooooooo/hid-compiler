pub use self::error::{BuildError, DeclarationKind, ValidationError, ValidationFailure};
pub use self::recovery::Recovery;
use crate::Location;
use crate::catalog::Catalog;
use crate::model::{Draft, PropertyKind};

mod error;
mod exact;
mod recovery;
mod structured;

/// collection depth limit for both encoding modes
pub const MAX_NESTING: usize = 128;

#[derive(Debug)]
pub struct ValidationAnalysis {
  pub failures: Vec<ValidationFailure>,
  pub catalog: Catalog,
  pub facts: Vec<LayoutFact>,
}

#[derive(Debug)]
pub struct LayoutFact {
  pub location: Location,
  pub value: LayoutFactValue,
}

#[derive(Debug)]
pub enum LayoutFactValue {
  MatchesDefault(PropertyKind),
  PadTo {
    added_bits: u64,
    same_as_implicit_padding: bool,
  },
}

pub(crate) fn check(input: &Draft, recovery: Option<&Recovery>) -> ValidationAnalysis {
  let mut failures = Vec::new();
  let mut facts = Vec::new();
  let complete = !recovery.is_some_and(|recovery| recovery.incomplete);
  let root = Location::default();

  let catalog = match input {
    Draft::Exact(items) => {
      if complete && items.is_empty() {
        failures.push(ValidationFailure::new(ValidationError::EmptyDescriptor, root.clone()));
      }
      exact::check(items, &root, 0, &mut failures);
      Catalog::default()
    },
    Draft::Structured(input) => structured::check(input, recovery, complete, &root, &mut failures, &mut facts),
  };

  ValidationAnalysis {
    failures,
    catalog,
    facts,
  }
}
