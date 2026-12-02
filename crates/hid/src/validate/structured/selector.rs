use super::super::ValidationError;
use super::Validator;
use crate::catalog::{Context, Page};
use crate::model::{Bounds, PageAtom, Selector, Usages};
use crate::numbers::ElementCount;
use crate::{Atom, Location, Step};

pub(crate) fn count(
  validator: &mut Validator<'_>,
  selector: &Selector,
  location: &Location,
  context: Context,
) -> Option<ElementCount> {
  let (page, usages) = match selector {
    Selector::Unresolved => {
      if validator.complete {
        validator.emit(ValidationError::IncompleteDescriptor, location.clone());
      }
      return None;
    },
    Selector::OnPage { page, usages } => (page, usages),
    Selector::Qualified(usages) => {
      let count = list_count(validator, usages.len(), location)?;
      let mut valid = true;
      for (index, (page, usage)) in usages.iter().enumerate() {
        let location = location.child(Step::SelectUsage(index));

        valid &= resolve_page(validator, page, location.child(Step::UsagePage))
          .is_some_and(|page| check_usage(validator, page, usage, location, context));
      }
      return valid.then_some(count);
    },
  };

  if let Usages::Range(range) = usages
    && range.start > range.end
  {
    validator.emit(ValidationError::ReversedUsageRange, location.child(Step::Value));
    return None;
  }

  let page = resolve_page(validator, page, location.child(Step::UsagePage))?;

  match usages {
    Usages::One(usage) => {
      check_usage(validator, page, usage, location.child(Step::SelectUsage(0)), context).then_some(ElementCount::ONE)
    },
    Usages::List(usages) => {
      let count = list_count(validator, usages.len(), location)?;
      let mut all_valid = true;
      for (index, usage) in usages.iter().enumerate() {
        all_valid &= check_usage(validator, page, usage, location.child(Step::SelectUsage(index)), context);
      }
      all_valid.then_some(count)
    },
    Usages::Range(range) => {
      let Bounds { start, end } = *range;

      if let Some(page) = page
        && !check_range(validator, page, start, end, location.child(Step::Value), context)
      {
        return None;
      }

      ElementCount::from_range(start, end)
    },
  }
}

fn list_count(validator: &mut Validator<'_>, count: usize, location: &Location) -> Option<ElementCount> {
  let count = ElementCount::from_len(count);

  if count.is_none() {
    validator.emit(ValidationError::InvalidUsageCount, location.clone());
  }

  count
}

fn resolve_page<'catalog>(
  validator: &mut Validator<'catalog>,
  page: &PageAtom,
  location: Location,
) -> Option<Option<Page<'catalog>>> {
  match page {
    PageAtom::Raw(_) => Some(None),
    PageAtom::Checked(atom) => match validator.catalog.page(atom) {
      Some(page) => Some(Some(page)),
      None => {
        validator.emit(ValidationError::UnknownPage { page: atom.clone() }, location);
        None
      },
    },
  }
}

fn check_usage(
  validator: &mut Validator<'_>,
  page: Option<Page<'_>>,
  usage: &Atom,
  location: Location,
  context: Context,
) -> bool {
  let Some(page) = page else {
    if matches!(usage, Atom::Id(_)) {
      return true;
    }

    validator.emit(ValidationError::RawUsageNotNumeric, location);
    return false;
  };

  let Some(kinds) = page.kinds(usage) else {
    validator.emit(
      ValidationError::UnknownUsage {
        usage: usage.clone(),
        page: page.name.to_owned(),
      },
      location,
    );
    return false;
  };

  if !context.allows(kinds) {
    validator.emit(
      ValidationError::IncompatibleUsageKind {
        usage: usage.clone(),
        context,
      },
      location,
    );

    return false;
  }

  true
}

fn check_range(
  validator: &mut Validator<'_>,
  page: Page<'_>,
  start: u16,
  end: u16,
  location: Location,
  context: Context,
) -> bool {
  let incompatible = if let Some(generator) = page.generator()
    && generator.start_id <= start
    && end <= generator.end_id
  {
    (!context.allows(generator.kinds)).then_some(start)
  } else {
    let mut incompatible = None;
    for id in start..=end {
      let Some(kinds) = page.kinds_for_id(id) else {
        validator.emit(
          ValidationError::UnresolvedUsageRange {
            id,
            page: page.name.to_owned(),
          },
          location,
        );

        return false;
      };

      if !context.allows(kinds) {
        incompatible.get_or_insert(id);
      }
    }

    incompatible
  };

  if let Some(id) = incompatible {
    validator.emit(ValidationError::IncompatibleRangeUsageKind { id, context }, location);

    return false;
  }

  true
}
