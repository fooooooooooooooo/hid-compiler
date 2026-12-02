use super::{MAX_NESTING, ValidationError, ValidationFailure};
use crate::model::Exact;
use crate::{Location, Step};

pub(crate) fn check(items: &[Exact], parent: &Location, depth: usize, failures: &mut Vec<ValidationFailure>) {
  for (index, item) in items.iter().enumerate() {
    let location = parent.child(Step::Child(index));

    match item {
      Exact::Collection { .. } if depth >= MAX_NESTING => {
        failures.push(ValidationFailure::new(ValidationError::NestingLimit { limit: MAX_NESTING }, location));
      },
      Exact::Collection { children, .. } => check(children, &location, depth + 1, failures),
      Exact::Item { tag, width, value } => {
        if !(0..(1_i128 << width.bits())).contains(value) {
          failures.push(ValidationFailure::new(
            ValidationError::ExactValueOverflow {
              tag: *tag,
              width: *width,
            },
            location.child(Step::Value),
          ));
        }
      },
    }
  }
}
