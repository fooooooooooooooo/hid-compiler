use std::collections::HashMap;

use super::super::{LayoutFact, LayoutFactValue, ValidationError, ValidationFailure};
use super::{Validator, selector};
use crate::catalog::Context;
use crate::model::{Bounds, Direction, Field, FieldKind, Property, PropertyKind};
use crate::numbers::{ElementCount, FieldWidth, PayloadBits};
use crate::{Location, Step};

pub(crate) fn properties<'a>(
  validator: &mut Validator<'_>,
  field: &'a Field,
  location: &Location,
  direction: Option<Direction>,
) -> Local<'a> {
  let incomplete = validator.recovery.is_some_and(|recovery| recovery.has_incomplete_properties(location));
  let mut local = Local {
    incomplete,
    ..Local::default()
  };

  let mut seen = HashMap::new();
  let before = validator.failures.len();
  let kind = field.kind;

  for (index, property) in field.properties.iter().enumerate() {
    let property_kind = property.kind();

    let property_location = location.child(Step::Property(index));

    if let Some(&previous) = seen.get(&property_kind) {
      validator.failures.push(
        ValidationFailure::new(
          ValidationError::DuplicateFieldProperty {
            property: property_kind,
          },
          property_location,
        )
        .with_related(Some(location.child(Step::Property(previous)))),
      );

      continue;
    }

    seen.insert(property_kind, index);

    if !property_kind.allows(kind) {
      validator.emit(
        ValidationError::InapplicableFieldProperty {
          property: property_kind,
        },
        property_location,
      );

      continue;
    }

    if property_kind == PropertyKind::Volatile && direction == Some(Direction::Input) {
      validator.emit(
        ValidationError::InapplicableInputProperty {
          property: property_kind,
        },
        property_location,
      );
      continue;
    }

    local.has_count |= property_kind == PropertyKind::Count;
    local.has_logical |= property_kind == PropertyKind::Logical;
    local.has_pad_to |= property_kind == PropertyKind::PadTo;
    let value_location = || property_location.child(Step::Value);

    match property {
      Property::Unresolved(_) => {
        if validator.complete {
          validator.emit(ValidationError::IncompleteDescriptor, value_location());
        }
      },
      Property::Bits(value) => {
        local.bits = check_item_size(validator, FieldWidth::from_raw(*value), value_location(), property_kind);
      },
      Property::Count(value) => {
        local.count = check_item_size(validator, ElementCount::from_raw(*value), value_location(), property_kind)
          .map(|count| (count, index));
      },
      Property::Logical(value) => {
        let value_location = value_location();

        if bounds(validator, value, &value_location, property_kind) {
          if kind == FieldKind::Array && value.start < 0 {
            validator.emit(ValidationError::NegativeArrayLogicalStart, value_location.child(Step::Start));
          } else {
            local.logical = Some((value, index));
          }
        }
      },
      Property::Physical(value) => {
        bounds(validator, value, &value_location(), property_kind);
      },
      Property::Unit(value) => {
        if u32::try_from(*value).is_err() {
          validator.emit(ValidationError::UnitOutOfRange, value_location());
        }
      },
      Property::UnitExponent(value) => {
        if !(-8..=7).contains(value) {
          validator.emit(ValidationError::UnitExponentOutOfRange, value_location());
        }
      },
      Property::PadTo(value) => match PayloadBits::from_raw(*value) {
        Some(target) => local.pad_to = Some((target, index)),
        None => validator.emit(ValidationError::PadToOutOfRange, value_location()),
      },
      Property::NoPadding => local.no_padding = Some(index),
      Property::BufferedBytes => local.buffered_bytes = Some(index),
      Property::LegacyRange => local.legacy_range = true,
      Property::Constant
      | Property::Relative
      | Property::NullState
      | Property::Wrap
      | Property::NonLinear
      | Property::NoPreferred
      | Property::Volatile => {},
    }
  }

  let kind_specific = match kind {
    FieldKind::Variable => PropertyKind::Logical,
    FieldKind::Array => PropertyKind::Count,
  };

  for required in [PropertyKind::Bits, kind_specific] {
    if !incomplete && !seen.contains_key(&required) {
      validator.emit(ValidationError::MissingFieldProperty { property: required }, location.child(Step::Kind));
    }
  }
  local.valid = before == validator.failures.len();

  local
}

fn check_item_size<T>(
  validator: &mut Validator<'_>,
  result: Option<T>,
  location: Location,
  property: PropertyKind,
) -> Option<T> {
  if result.is_none() {
    validator.emit(ValidationError::FieldSizeOutOfRange { property }, location);
  }

  result
}

fn bounds(validator: &mut Validator<'_>, value: &Bounds<i128>, location: &Location, property: PropertyKind) -> bool {
  let Bounds { start, end } = *value;

  if start > end {
    validator.emit(ValidationError::ReversedBounds { property }, location.clone());
    return false;
  }

  let max_fits = if start < 0 { i32::try_from(end).is_ok() } else { u32::try_from(end).is_ok() };
  let mut ok = true;
  for (step, fits) in [(Step::Start, i32::try_from(start).is_ok()), (Step::End, max_fits)] {
    if !fits {
      validator.emit(ValidationError::BoundOutOfRange { property }, location.child(step));

      ok = false;
    }
  }

  ok
}

pub(crate) fn size(
  validator: &mut Validator<'_>,
  field: &Field,
  location: &Location,
  local: &Local<'_>,
  offset: Option<PayloadBits>,
) -> Option<(PayloadBits, PayloadBits)> {
  let before = validator.failures.len();

  let kind = field.kind;

  let selector_location = location.child(Step::Selector);
  let selected = selector::count(validator, &field.selector, &selector_location, Context::from(kind));

  let default_logical = (kind == FieldKind::Array && !local.has_logical && !local.incomplete)
    .then_some(())
    .and(selected)
    .map(|count| (1, i128::from(count.get())));

  let logical = local.logical.map(|(range, _)| (range.start, range.end)).or(default_logical);

  let logical_location = || {
    local
      .logical
      .map_or_else(|| selector_location.clone(), |(_, index)| location.child(Step::Property(index)).child(Step::Value))
  };

  if let (Some(bits), Some((start, end))) = (local.bits, logical)
    && !local.legacy_range
    && !fits_field(start, end, bits)
  {
    validator.emit(ValidationError::LogicalRangeDoesNotFit { bits: bits.get() }, logical_location());
  }

  if kind == FieldKind::Array
    && let (Some(selected), Some((start, end))) = (selected, logical)
    && local.has_logical
    && end - start + 1 != i128::from(selected.get())
  {
    validator.emit(
      ValidationError::ArrayLogicalCount {
        selected: selected.get(),
      },
      logical_location(),
    );
  }

  let count = match (kind, local.count) {
    (FieldKind::Variable, Some((count, index))) => {
      if let Some(selected) = selected
        && count < selected
      {
        validator.emit(
          ValidationError::VariableCountTooSmall {
            selected: selected.get(),
          },
          location.child(Step::Property(index)).child(Step::Value),
        );
        None
      } else {
        Some(count)
      }
    },
    (FieldKind::Variable, None) if !local.has_count && !local.incomplete => selected,
    (FieldKind::Array, Some((count, _))) => Some(count),
    _ => None,
  };

  let used = local.bits.zip(count).map(|(bits, count)| PayloadBits::field(bits, count));

  if let Some(index) = local.buffered_bytes {
    let flag = || location.child(Step::Property(index));
    if used.is_some_and(|used| !used.is_byte_aligned()) {
      validator.emit(ValidationError::BufferedBytesLength, flag());
    }

    if let Some(offset) = offset
      && !offset.is_byte_aligned()
    {
      validator.emit(ValidationError::BufferedBytesOffset { offset: offset.get() }, flag());
    }
  }

  let used = used?;
  let effective = if let Some((target, index)) = local.pad_to {
    if target < used {
      validator.emit(
        ValidationError::PadToTooSmall {
          target: target.get(),
          used: used.get(),
        },
        location.child(Step::Property(index)).child(Step::Value),
      );
    }

    target
  } else if local.has_pad_to || local.incomplete {
    return None;
  } else {
    used
  };

  let selected = selected?;
  if !local.valid || before != validator.failures.len() {
    return None;
  }

  if let (Some(facts), Some(count)) = (&mut validator.facts, count) {
    for (index, property) in field.properties.iter().enumerate() {
      let matches_default = match property {
        Property::Count(_) => kind == FieldKind::Variable && count == selected,
        Property::Logical(_) => kind == FieldKind::Array && logical == Some((1, i128::from(selected.get()))),
        Property::Physical(bounds) => bounds.start == 0 && bounds.end == 0,
        Property::Unit(value) | Property::UnitExponent(value) => *value == 0,
        _ => false,
      };

      if matches_default {
        facts.push(LayoutFact {
          location: location.child(Step::Property(index)),
          value: LayoutFactValue::MatchesDefault(property.kind()),
        });
      }
    }
  }

  Some((used, effective))
}

#[derive(Default)]
pub(crate) struct Local<'a> {
  valid: bool,
  incomplete: bool,
  bits: Option<FieldWidth>,
  has_count: bool,
  count: Option<(ElementCount, usize)>,
  has_logical: bool,
  logical: Option<(&'a Bounds<i128>, usize)>,
  pub(crate) no_padding: Option<usize>,
  buffered_bytes: Option<usize>,
  legacy_range: bool,
  has_pad_to: bool,
  pub(crate) pad_to: Option<(PayloadBits, usize)>,
}

fn fits_field(start: i128, end: i128, bits: FieldWidth) -> bool {
  // local validation already checked range order and 32-bit HID item limits
  let bits = bits.get();
  if bits >= 32 {
    return true;
  }

  if start < 0 {
    let limit = 1_i128 << (bits - 1);
    start >= -limit && end < limit
  } else {
    end < (1_i128 << bits)
  }
}
