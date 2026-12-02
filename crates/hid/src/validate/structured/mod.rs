use std::collections::{BTreeMap, BTreeSet};

use super::{LayoutFact, LayoutFactValue, MAX_NESTING, Recovery, ValidationError, ValidationFailure};
use crate::catalog::{Catalog, Context};
use crate::model::{
  Collection, CollectionKind, Direction, DraftReportId, FieldItem, LayoutItem, Selector, Structured, Usages,
};
use crate::numbers::{ElementCount, PayloadBits, ReportId, ReportKey};
use crate::{Location, Step};

mod field;
mod selector;

pub(crate) fn check(
  input: &Structured,
  recovery: Option<&Recovery>,
  complete: bool,
  root: &Location,
  failures: &mut Vec<ValidationFailure>,
  facts: &mut Vec<LayoutFact>,
) -> Catalog {
  let catalog = Catalog::build_recovered(&input.pages, failures, recovery);

  if complete && input.applications.is_empty() {
    failures.push(ValidationFailure::new(ValidationError::EmptyDescriptor, root.clone()));
  }

  let mut validator = Validator {
    catalog: &catalog,
    failures,
    facts: recovery.map(|_| facts),
    complete,
    recovery,
    reports: BTreeMap::new(),
    uncertain: BTreeSet::new(),
    mode: None,
    mixed: false,
  };

  let gap = validator.missing_child_index(root);
  let no_padding = input.no_padding.then(|| root.child(Step::NoPadding));

  for (index, application) in input.applications.iter().enumerate() {
    if gap == Some(index) {
      validator.invalidate(None, None);
    }

    let location = root.child(Step::Application(index));
    if application.kind != CollectionKind::Application {
      validator.emit(ValidationError::InvalidRootCollection, location.child(Step::Kind));
    }
    validator.layout(application, &location, no_padding.as_ref(), 0);
  }

  if gap == Some(input.applications.len()) {
    validator.invalidate(None, None);
  }

  validator.finish();
  catalog
}

struct Validator<'a> {
  catalog: &'a Catalog,
  failures: &'a mut Vec<ValidationFailure>,
  facts: Option<&'a mut Vec<LayoutFact>>,
  complete: bool,
  recovery: Option<&'a Recovery>,
  reports: BTreeMap<ReportKey, Payload>,
  // either wildcard means a recovered fragment could belong to any matching report
  uncertain: BTreeSet<(Option<Direction>, Option<Option<ReportId>>)>,
  mode: Option<(bool, Location)>,
  mixed: bool,
}

struct Payload {
  bits: Option<PayloadBits>,
  last: Location,
  no_padding: Option<Location>,
  tail_pad_to: Option<usize>,
}

impl<'catalog> Validator<'catalog> {
  fn missing_child_index(&self, location: &Location) -> Option<usize> {
    self.recovery?.missing_child_index(location)
  }

  fn invalidate(&mut self, direction: Option<Direction>, id: Option<Option<ReportId>>) {
    if self.uncertain.insert((direction, id)) {
      for (&(other_direction, other_id), payload) in &mut self.reports {
        if direction.is_none_or(|direction| direction == other_direction) && id.is_none_or(|id| id == other_id) {
          payload.bits = None;
        }
      }
    }
  }

  fn layout(
    &mut self,
    collection: &Collection<LayoutItem>,
    location: &Location,
    inherited: Option<&Location>,
    depth: usize,
  ) {
    if !self.collection(collection, location, depth) {
      self.invalidate(None, None);
      return;
    }

    let gap = self.missing_child_index(location);
    let no_padding = collection.no_padding.then(|| location.child(Step::NoPadding));
    let inherited = no_padding.as_ref().or(inherited);

    for (index, item) in collection.children.iter().enumerate() {
      if gap == Some(index) {
        self.invalidate(None, None);
      }

      let child = location.child(Step::Child(index));
      match item {
        LayoutItem::Collection(collection) => self.layout(collection, &child, inherited, depth + 1),
        LayoutItem::Report(report) => {
          let id = report.id.map_or(DraftReportId::Unnumbered, DraftReportId::Numbered);
          self.report(Some(report.direction), id, report.no_padding, &report.children, &child, inherited, depth + 1);
        },
        LayoutItem::UnresolvedReport {
          direction,
          id,
          no_padding,
          children,
        } => {
          if self.complete {
            self.emit(ValidationError::IncompleteDescriptor, child.clone());
          }

          self.report(*direction, *id, *no_padding, children, &child, inherited, depth + 1);
        },
      }
    }

    if gap == Some(collection.children.len()) {
      self.invalidate(None, None);
    }
  }

  fn collection<T>(&mut self, collection: &Collection<T>, location: &Location, depth: usize) -> bool {
    if depth >= MAX_NESTING {
      self.emit(ValidationError::NestingLimit { limit: MAX_NESTING }, location.clone());
      return false;
    }

    if self.complete && collection.children.is_empty() {
      self.emit(ValidationError::EmptyCollection, location.clone());
    }

    if let Some(selector) = &collection.selector {
      let anchor = location.child(Step::Selector);
      if matches!(selector, Selector::OnPage {
        usages: Usages::Range(_),
        ..
      }) {
        self.emit(ValidationError::InvalidCollectionSelector, anchor);
      } else {
        let count = selector::count(self, selector, &anchor, Context::from(collection.kind));
        if count.is_some_and(|count| count != ElementCount::ONE) {
          self.emit(ValidationError::InvalidCollectionSelector, anchor);
        }
      }
    } else if collection.kind == CollectionKind::Application {
      self.emit(ValidationError::MissingCollectionUsage, location.child(Step::Selector));
    }

    true
  }

  #[expect(clippy::too_many_arguments)]
  fn report(
    &mut self,
    direction: Option<Direction>,
    id: DraftReportId,
    no_padding: bool,
    children: &[FieldItem],
    location: &Location,
    inherited: Option<&Location>,
    depth: usize,
  ) {
    let checked_id = self.report_id(id, location);
    let key = direction.zip(checked_id);

    match (direction, id, checked_id) {
      (_, DraftReportId::Unknown, _) | (None, _, Some(_)) => self.invalidate(direction, checked_id),
      _ => {},
    }

    let no_padding = no_padding.then(|| location.child(Step::NoPadding));
    let disabled = no_padding.as_ref().or(inherited);

    let bits = key.and_then(|key @ (direction, id)| {
      if let Some(prior) = self.reports.get(&key) {
        return prior.bits;
      }

      [(None, None), (None, Some(id)), (Some(direction), None)]
        .into_iter()
        .all(|key| !self.uncertain.contains(&key))
        .then_some(PayloadBits::ZERO)
    });

    if self.complete && children.is_empty() {
      self.emit(ValidationError::EmptyReport, location.child(Step::Direction));
    }

    let mut payload = Payload {
      bits,
      last: location.child(Step::Direction),
      no_padding: disabled.cloned(),
      tail_pad_to: None,
    };
    self.fields(children, location, disabled, &mut payload, direction, depth, true);

    if let Some(key) = key {
      self.reports.insert(key, payload);
    }
  }

  fn report_id(&mut self, id: DraftReportId, location: &Location) -> Option<Option<ReportId>> {
    let (id, anchor) = match id {
      DraftReportId::Unknown => return None,
      DraftReportId::Unnumbered => (None, location.child(Step::Direction)),
      DraftReportId::Numbered(id) => {
        let anchor = location.child(Step::Id);
        let Some(value) = ReportId::from_raw(id) else {
          self.emit(ValidationError::ReportIdOutOfRange, anchor);
          return None;
        };
        (Some(value), anchor)
      },
    };

    let numbered = id.is_some();
    match &self.mode {
      Some((first_numbered, first)) if *first_numbered != numbered && !self.mixed => {
        self
          .failures
          .push(ValidationFailure::new(ValidationError::MixedReportIds, anchor).with_related(Some(first.clone())));
        self.mixed = true;
      },
      None => self.mode = Some((numbered, anchor)),
      _ => {},
    }

    Some(id)
  }

  #[expect(clippy::too_many_arguments)]
  fn fields(
    &mut self,
    items: &[FieldItem],
    parent: &Location,
    inherited: Option<&Location>,
    payload: &mut Payload,
    direction: Option<Direction>,
    depth: usize,
    report_level: bool,
  ) {
    let gap = self.missing_child_index(parent);

    for (index, item) in items.iter().enumerate() {
      if gap == Some(index) {
        payload.bits = None;
      }

      let location = parent.child(Step::Child(index));
      payload.tail_pad_to = None;

      match item {
        FieldItem::Collection(collection) => {
          if !self.collection(collection, &location, depth) {
            payload.bits = None;
            continue;
          }

          let no_padding = collection.no_padding.then(|| location.child(Step::NoPadding));
          self.fields(
            &collection.children,
            &location,
            no_padding.as_ref().or(inherited),
            payload,
            direction,
            depth + 1,
            false,
          );
        },
        FieldItem::Field(field) => {
          let local = field::properties(self, field, &location, direction);
          let size = field::size(self, field, &location, &local, payload.bits);
          payload.no_padding =
            local.no_padding.map(|index| location.child(Step::Property(index))).or_else(|| inherited.cloned());

          if let Some(facts) = &mut self.facts
            && let Some((used, footprint)) = size
            && let Some((_, index)) = local.pad_to
            && let Some(extra) = footprint.checked_sub(used)
          {
            if report_level && extra != PayloadBits::ZERO && extra < PayloadBits::BYTE {
              // implicit padding goes outside nested field collections
              payload.tail_pad_to = Some(facts.len());
            }

            facts.push(LayoutFact {
              location: location.child(Step::Property(index)),
              value: LayoutFactValue::PadTo {
                added_bits: extra.get(),
                same_as_implicit_padding: false,
              },
            });
          }

          payload.last = location;
          self.add_bits(payload, size.map(|(_, footprint)| footprint));
        },
        FieldItem::Padding(bits) => {
          let size = PayloadBits::explicit_padding(*bits);
          if size.is_none() {
            self.emit(ValidationError::PaddingOutOfRange, location.child(Step::Value));
          }

          payload.last = location;
          payload.no_padding = inherited.cloned();
          self.add_bits(payload, size);
        },
      }
    }

    if gap == Some(items.len()) {
      payload.bits = None;
    }
  }

  fn add_bits(&mut self, payload: &mut Payload, size: Option<PayloadBits>) {
    payload.bits = payload.bits.zip(size).and_then(|(total, size)| {
      let result = total.checked_add(size);
      if result.is_none() {
        self.emit(ValidationError::ReportSizeOverflow, payload.last.clone());
      }

      result
    });
  }

  fn finish(mut self) {
    for ((direction, id), payload) in std::mem::take(&mut self.reports) {
      let Some(bits) = payload.bits else {
        continue;
      };
      let tail = bits.byte_padding();
      if tail == PayloadBits::ZERO {
        if payload.no_padding.is_none()
          && let Some(index) = payload.tail_pad_to
          && let Some(facts) = &mut self.facts
          && let LayoutFactValue::PadTo {
            same_as_implicit_padding,
            ..
          } = &mut facts[index].value
        {
          *same_as_implicit_padding = true;
        }
        continue;
      }

      if let Some(disabled) = payload.no_padding {
        self.failures.push(
          ValidationFailure::new(
            ValidationError::UnalignedReport {
              direction,
              id: id.map(ReportId::get),
              bits: bits.get(),
            },
            disabled,
          )
          .with_related(Some(payload.last)),
        );
      } else if bits.checked_add(tail).is_none() {
        self.emit(ValidationError::ImplicitPaddingOverflow, payload.last);
      }
    }
  }

  fn emit(&mut self, error: ValidationError, location: Location) {
    self.failures.push(ValidationFailure::new(error, location));
  }
}
