use std::collections::HashMap;
use std::ops::Range;

use hid::model::PropertyKind;
use hid::validate::{DeclarationKind, LayoutFact, LayoutFactValue};
use hid::{Atom, Location, ValidationError, ValidationFailure};

use crate::DiagnosticCode;

pub type Span = Range<usize>;

/// byte ranges in UTF-8 source for one lowered descriptor
///
/// structural edits invalidate these ranges
#[derive(Debug)]
pub(crate) struct SourceMap(HashMap<Location, Span>);

impl SourceMap {
  pub fn new(entries: Vec<(Location, Span)>) -> Self {
    Self(entries.into_iter().collect())
  }

  fn span(&self, location: &Location) -> Option<Span> {
    if let Some(span) = self.0.get(location) {
      return Some(span.clone());
    }

    let mut parent = location.parent();
    while let Some(location) = parent {
      if let Some(span) = self.0.get(&location) {
        return Some(span.clone());
      }
      parent = location.parent();
    }

    None
  }

  pub fn locate(&self, failure: ValidationFailure) -> Diagnostic {
    let (code, message) = describe(failure.error);
    Diagnostic {
      code,
      span: self.span(&failure.location).unwrap_or(0..0),
      message,
      related: failure.related.and_then(|location| self.span(&location)),
    }
  }

  pub fn hint(&self, fact: LayoutFact) -> Option<Diagnostic> {
    let span = self.span(&fact.location)?;
    let message = match fact.value {
      LayoutFactValue::MatchesDefault(property) => match property {
        PropertyKind::Count => "variable count defaults to the number of selected usages",
        PropertyKind::Logical => "array logical bounds default to 1 through the number of selected usages",
        PropertyKind::Physical => "physical bounds default to `0..=0`",
        PropertyKind::Unit => "unit defaults to none (`0`)",
        PropertyKind::UnitExponent => "unit exponent defaults to `0`",
        _ => return None,
      }
      .into(),
      LayoutFactValue::PadTo { added_bits: 0, .. } => "field size already matches `pad_to`".into(),
      LayoutFactValue::PadTo {
        added_bits,
        same_as_implicit_padding: true,
      } => {
        format!("automatic report padding already adds these {added_bits} bits")
      },
      LayoutFactValue::PadTo { .. } => return None,
    };

    Some(Diagnostic::new(DiagnosticCode::UnnecessaryAttribute, span, message))
  }
}

#[derive(Debug)]
pub struct Diagnostic {
  pub code: DiagnosticCode,
  pub span: Span,
  pub message: String,
  pub related: Option<Span>,
}

impl Diagnostic {
  pub fn new(code: DiagnosticCode, span: Span, message: impl Into<String>) -> Self {
    Self {
      code,
      span,
      message: message.into(),
      related: None,
    }
  }
}

fn describe(error: ValidationError) -> (DiagnosticCode, String) {
  use DiagnosticCode as Code;
  use ValidationError::*;

  match error {
    ArrayLogicalCount { selected } => (
      Code::ArrayLogicalCount,
      format!("array logical range must have {selected} values to match usage count"),
    ),
    BoundOutOfRange { property } => (
      Code::BoundOutOfRange,
      format!("`{}` bound does not fit in a HID item of up to 32 bits", property.name()),
    ),
    BufferedBytesLength => (
      Code::BufferedBytesLength,
      "flag `buffered_bytes` requires a whole number of bytes before padding".into(),
    ),
    BufferedBytesOffset { offset } => (
      Code::BufferedBytesOffset,
      format!("field with `buffered_bytes` starts at bit {offset} instead of a byte boundary"),
    ),
    CustomIdOutOfRange { declaration } => {
      let subject = match declaration {
        DeclarationKind::Page => "usage page",
        DeclarationKind::Usage => "usage",
      };

      (Code::CustomIdOutOfRange, format!("{subject} ID must be in `1..=65535`"))
    },
    DescriptorSizeOverflow { limit } => {
      (Code::DescriptorSizeOverflow, format!("encoded HID descriptor exceeds {limit} bytes"))
    },
    DuplicateFieldProperty { property } => {
      (Code::DuplicateFieldProperty, format!("duplicate `{}` property", property.name()))
    },
    DuplicateUsageKind => (Code::DuplicateUsageKind, "duplicate usage kind".into()),
    EmptyCollection => (Code::EmptyCollection, "collection requires at least one child".into()),
    EmptyDescriptor => (Code::EmptyDescriptor, "expected an HID descriptor".into()),
    EmptyReport => (Code::EmptyReport, "report requires at least one child".into()),
    EmptyUsagePage => (Code::EmptyUsagePage, "usage page requires at least one usage declaration".into()),
    ExactValueOverflow { tag, width } => {
      (Code::ExactValueOverflow, format!("value for `{}` does not fit in `u{}`", tag.name(), width.bits()))
    },
    FieldSizeOutOfRange { property } => {
      (Code::FieldSizeOutOfRange, format!("property `{}` must be a positive `u32`", property.name()))
    },
    GeneratedPageOverlay => (Code::GeneratedPageOverlay, "generated usage pages cannot be extended".into()),
    InapplicableFieldProperty { property } => (
      Code::InapplicableFieldProperty,
      format!("property `{}` is only allowed on variable fields", property.name()),
    ),
    InapplicableInputProperty { property } => (
      Code::InapplicableFieldProperty,
      format!("property `{}` is not allowed on input fields", property.name()),
    ),
    IncompatibleUsageKind { usage, context } => (
      Code::IncompatibleUsageKind,
      format!("usage `{}` is not valid in {}", display_atom(&usage), context.name()),
    ),
    IncompatibleRangeUsageKind { id, context } => (
      Code::IncompatibleUsageKind,
      format!("usage range includes ID `0x{id:04X}` not valid in {}", context.name()),
    ),
    IncompatibleUsageKinds { name, id } => {
      (Code::IncompatibleUsageKinds, format!("usage `{name:?}` (`0x{id:04X}`) already has different kinds"))
    },
    IncompleteDescriptor => (Code::IncompleteDescriptor, "expected a complete HID descriptor".into()),
    InvalidCollectionSelector => (Code::InvalidCollectionSelector, "collection requires a single `Usage` item".into()),
    InvalidRootCollection => {
      (Code::InvalidRootCollection, "structured collection at the root must use `application`".into())
    },
    InvalidUsageCount => (Code::InvalidUsageCount, "usage list must contain 1 to `u32::MAX` usages".into()),
    LogicalRangeDoesNotFit { bits } => {
      (Code::LogicalRangeDoesNotFit, format!("logical range does not fit with `bits({bits})`"))
    },
    MissingCollectionUsage => (Code::MissingCollectionUsage, "application collection requires a usage".into()),
    MissingFieldProperty { property } => (Code::MissingFieldProperty, format!("field requires `{}`", property.name())),
    MissingUsageKinds => (Code::MissingUsageKinds, "usage requires at least one kind".into()),
    MixedReportIds => (Code::MixedReportIds, "cannot mix numbered and unnumbered reports".into()),
    NegativeArrayLogicalStart => (Code::NegativeArrayLogicalStart, "array logical minimum cannot be negative".into()),
    NestingLimit { limit } => (Code::NestingLimit, format!("collection nesting exceeds {limit} levels")),
    PaddingOutOfRange => (Code::PaddingOutOfRange, "padding must be a positive bit count".into()),
    PadToOutOfRange => (Code::PadToOutOfRange, "padding target `pad_to` must fit in `u64`".into()),
    PadToTooSmall { target, used } => (
      Code::PadToTooSmall,
      format!("padding target of {target} bits is smaller than field size of {used} bits"),
    ),
    PageCollision { name, id } => {
      (Code::PageCollision, format!("usage page name or ID conflicts with `{name:?}` (`0x{id:04X}`)"))
    },
    RawUsageNotNumeric => (Code::RawUsageNotNumeric, "raw usages require numeric IDs".into()),
    ReportIdOutOfRange => (Code::ReportIdOutOfRange, "report ID must be in `1..=255`".into()),
    ReportSizeOverflow => (Code::ReportSizeOverflow, "report payload bit count exceeds `u64::MAX`".into()),
    ImplicitPaddingOverflow => (
      Code::ReportSizeOverflow,
      "implicit padding would make report payload bit count exceed `u64::MAX`".into(),
    ),
    ReversedBounds { property } => {
      (Code::ReversedBounds, format!("`{}` minimum cannot exceed maximum", property.name()))
    },
    ReversedUsageRange => (Code::ReversedUsageRange, "usage range start cannot exceed its end".into()),
    UnalignedReport { direction, id, bits } => {
      let direction = direction.name();
      let report = match id {
        Some(id) => format!("{direction} report {id}"),
        None => format!("unnumbered {direction} report"),
      };

      (
        Code::UnalignedReport,
        format!("{report} has {bits} payload bits but `no_padding` requires byte alignment"),
      )
    },
    UnitExponentOutOfRange => (Code::UnitExponentOutOfRange, "unit exponent must be in `-8..=7`".into()),
    UnitOutOfRange => (Code::UnitOutOfRange, "unit value must fit in `u32`".into()),
    UnknownPage { page } => (Code::UnknownPage, format!("unknown usage page `{}`", display_atom(&page))),
    UnknownUsage { usage, page } => {
      (Code::UnknownUsage, format!("unknown usage `{}` on page `{page:?}`", display_atom(&usage)))
    },
    UnresolvedUsageRange { id, page } => (
      Code::UnresolvedUsageRange,
      format!("usage range includes undefined ID `0x{id:04X}` on page `{page:?}`"),
    ),
    UsageCollision { name, id } => {
      (Code::UsageCollision, format!("usage name or ID conflicts with `{name:?}` (`0x{id:04X}`)"))
    },
    VariableCountTooSmall { selected } => {
      (Code::VariableCountTooSmall, format!("variable count must be at least {selected} to fit all usages"))
    },
  }
}

fn display_atom(atom: &Atom) -> String {
  match atom {
    Atom::Name(name) => format!("{name:?}"),
    Atom::Id(id) => format!("0x{id:04X}"),
  }
}
