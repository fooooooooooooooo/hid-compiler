use std::fmt;

macro_rules! diagnostic_codes {
  ($($variant:ident = $code:literal),* $(,)?) => {
    /// stable diagnostic identity independent of display text
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum DiagnosticCode {
      $($variant,)*
    }

    impl DiagnosticCode {
      pub const fn as_str(self) -> &'static str {
        match self {
          $(Self::$variant => $code,)*
        }
      }
    }
  };
}

diagnostic_codes! {
  ArrayLogicalCount = "array-logical-count",
  BoundOutOfRange = "bound-out-of-range",
  BufferedBytesLength = "buffered-bytes-length",
  BufferedBytesOffset = "buffered-bytes-offset",
  CustomIdOutOfRange = "custom-id-out-of-range",
  DescriptorSizeOverflow = "descriptor-size-overflow",
  DuplicateFieldProperty = "duplicate-field-property",
  DuplicateUsageKind = "duplicate-usage-kind",
  EmptyDescriptor = "empty-descriptor",
  ExactValueOverflow = "exact-value-overflow",
  FieldSizeOutOfRange = "field-size-out-of-range",
  FieldSizeOverflow = "field-size-overflow",
  GeneratedPageOverlay = "generated-page-overlay",
  InapplicableFieldProperty = "inapplicable-field-property",
  IncompatibleUsageKind = "incompatible-usage-kind",
  IncompatibleUsageKinds = "incompatible-usage-kinds",
  IncompleteDescriptor = "incomplete-descriptor",
  IntegerOverflow = "integer-overflow",
  InvalidInteger = "invalid-integer",
  InvalidString = "invalid-string",
  InvalidUsageCount = "invalid-usage-count",
  LogicalRangeDoesNotFit = "logical-range-does-not-fit",
  MissingFieldProperty = "missing-field-property",
  MissingCollectionUsage = "missing-collection-usage",
  InvalidCollectionSelector = "invalid-collection-selector",
  InvalidRootCollection = "invalid-root-collection",
  EmptyCollection = "empty-collection",
  EmptyReport = "empty-report",
  EmptyUsagePage = "empty-usage-page",
  MissingUsageKinds = "missing-usage-kinds",
  MixedReportIds = "mixed-report-ids",
  NegativeArrayLogicalStart = "negative-array-logical-start",
  NestingLimit = "nesting-limit",
  PaddingOutOfRange = "padding-out-of-range",
  PadToOutOfRange = "pad-to-out-of-range",
  PadToTooSmall = "pad-to-too-small",
  PageCollision = "page-collision",
  RawUsageNotNumeric = "raw-usage-not-numeric",
  ReportIdOutOfRange = "report-id-out-of-range",
  ReportSizeOverflow = "report-size-overflow",
  ReversedBounds = "reversed-bounds",
  ReversedUsageRange = "reversed-usage-range",
  SyntaxError = "syntax.error",
  SyntaxMissing = "syntax.missing",
  UnalignedReport = "unaligned-report",
  UnitExponentOutOfRange = "unit-exponent-out-of-range",
  UnitOutOfRange = "unit-out-of-range",
  UnknownPage = "unknown-page",
  UnknownUsage = "unknown-usage",
  UnknownUsageKind = "unknown-usage-kind",
  UnnecessaryAttribute = "unnecessary-attribute",
  UnresolvedUsageRange = "unresolved-usage-range",
  UsageCollision = "usage-collision",
  UsageIdOutOfRange = "usage-id-out-of-range",
  VariableCountTooSmall = "variable-count-too-small",
}

impl fmt::Display for DiagnosticCode {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}
