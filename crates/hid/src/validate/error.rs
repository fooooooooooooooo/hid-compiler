use std::fmt;

use crate::catalog::Context;
use crate::model::{Direction, ExactTag, ExactWidth, PropertyKind};
use crate::{Atom, Location};

#[derive(Debug)]
pub struct BuildError {
  pub failures: Vec<ValidationFailure>,
}

impl fmt::Display for BuildError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.failures.first() {
      Some(failure) => write!(f, "invalid HID descriptor: {:?}", failure.error),
      None => f.write_str("invalid HID descriptor"),
    }
  }
}

impl std::error::Error for BuildError {}

/// semantic error anchored in the original unchecked draft
#[derive(Debug, PartialEq, Eq)]
pub struct ValidationFailure {
  pub error: ValidationError,
  pub location: Location,
  pub related: Option<Location>,
}

impl ValidationFailure {
  pub(crate) fn new(error: ValidationError, location: Location) -> Self {
    Self {
      error,
      location,
      related: None,
    }
  }

  pub(crate) fn with_related(mut self, related: Option<Location>) -> Self {
    self.related = related;
    self
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ValidationError {
  ArrayLogicalCount {
    selected: u32,
  },
  BoundOutOfRange {
    property: PropertyKind,
  },
  BufferedBytesLength,
  BufferedBytesOffset {
    offset: u64,
  },
  CustomIdOutOfRange {
    declaration: DeclarationKind,
  },
  DescriptorSizeOverflow {
    limit: usize,
  },
  DuplicateFieldProperty {
    property: PropertyKind,
  },
  DuplicateUsageKind,
  EmptyCollection,
  EmptyDescriptor,
  EmptyReport,
  EmptyUsagePage,
  ExactValueOverflow {
    tag: ExactTag,
    width: ExactWidth,
  },
  FieldSizeOutOfRange {
    property: PropertyKind,
  },
  GeneratedPageOverlay,
  InapplicableFieldProperty {
    property: PropertyKind,
  },
  InapplicableInputProperty {
    property: PropertyKind,
  },
  IncompatibleUsageKind {
    usage: Atom,
    context: Context,
  },
  IncompatibleRangeUsageKind {
    id: u16,
    context: Context,
  },
  IncompatibleUsageKinds {
    name: String,
    id: u16,
  },
  IncompleteDescriptor,
  InvalidCollectionSelector,
  InvalidRootCollection,
  InvalidUsageCount,
  LogicalRangeDoesNotFit {
    bits: u32,
  },
  MissingCollectionUsage,
  MissingFieldProperty {
    property: PropertyKind,
  },
  MissingUsageKinds,
  MixedReportIds,
  NegativeArrayLogicalStart,
  NestingLimit {
    limit: usize,
  },
  PaddingOutOfRange,
  PadToOutOfRange,
  PadToTooSmall {
    target: u64,
    used: u64,
  },
  PageCollision {
    name: String,
    id: u16,
  },
  RawUsageNotNumeric,
  ReportIdOutOfRange,
  ReportSizeOverflow,
  ImplicitPaddingOverflow,
  ReversedBounds {
    property: PropertyKind,
  },
  ReversedUsageRange,
  UnalignedReport {
    direction: Direction,
    id: Option<u8>,
    bits: u64,
  },
  UnitExponentOutOfRange,
  UnitOutOfRange,
  UnknownPage {
    page: Atom,
  },
  UnknownUsage {
    usage: Atom,
    page: String,
  },
  UnresolvedUsageRange {
    id: u16,
    page: String,
  },
  UsageCollision {
    name: String,
    id: u16,
  },
  VariableCountTooSmall {
    selected: u32,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclarationKind {
  Page,
  Usage,
}
