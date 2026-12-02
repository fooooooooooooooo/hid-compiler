use crate::generated::UsageKind;
use crate::validate::{Recovery, ValidationAnalysis};
use crate::{BuildError, encode, validate};

/// validated HID report descriptor with encoded bytes ready to read
#[derive(Debug)]
pub struct Descriptor {
  bytes: Vec<u8>,
}

impl Descriptor {
  pub fn as_bytes(&self) -> &[u8] {
    &self.bytes
  }
}

/// unchecked descriptor input that must pass `build` before encoding is available
pub struct DescriptorBuilder(Draft);

pub(crate) enum Draft {
  Structured(Structured),
  Exact(Vec<Exact>),
}

impl DescriptorBuilder {
  pub fn structured(input: Structured) -> Self {
    Self(Draft::Structured(input))
  }

  pub fn exact(items: Vec<Exact>) -> Self {
    Self(Draft::Exact(items))
  }

  pub fn build(self) -> Result<Descriptor, BuildError> {
    let analysis = validate::check(&self.0, None);

    if !analysis.failures.is_empty() {
      return Err(BuildError {
        failures: analysis.failures,
      });
    }

    Ok(Descriptor {
      bytes: encode::encode(&self.0, &analysis.catalog)?,
    })
  }

  /// check usable parts of an incomplete draft without producing bytes
  pub fn analyze(&self, recovery: &Recovery) -> ValidationAnalysis {
    validate::check(&self.0, Some(recovery))
  }
}

impl Drop for Draft {
  fn drop(&mut self) {
    // drain iteratively so even drafts rejected for excessive nesting drop safely
    match self {
      Self::Exact(items) => {
        while let Some(item) = items.pop() {
          if let Exact::Collection { mut children, .. } = item {
            items.append(&mut children);
          }
        }
      },
      Self::Structured(input) => {
        let mut layout = Vec::new();
        let mut fields = Vec::new();

        for application in &mut input.applications {
          layout.append(&mut application.children);
          while let Some(item) = layout.pop() {
            match item {
              LayoutItem::Collection(mut collection) => layout.append(&mut collection.children),
              LayoutItem::Report(mut report) => fields.append(&mut report.children),
              LayoutItem::UnresolvedReport { mut children, .. } => fields.append(&mut children),
            }

            while let Some(item) = fields.pop() {
              if let FieldItem::Collection(mut collection) = item {
                fields.append(&mut collection.children);
              }
            }
          }
        }
      },
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Atom {
  Name(String),
  Id(u16),
}

#[derive(Debug)]
pub struct Structured {
  pub optimize: bool,
  pub no_padding: bool,
  pub pages: Vec<PageDecl>,
  pub applications: Vec<Collection<LayoutItem>>,
}

#[derive(Debug)]
pub struct PageDecl {
  pub id: i128,
  pub name: String,
  pub usages: Vec<UsageDecl>,
}

#[derive(Debug)]
pub struct UsageDecl {
  pub id: i128,
  pub name: String,
  pub kinds: Vec<UsageKind>,
}

#[derive(Debug)]
pub struct Collection<T> {
  pub kind: CollectionKind,
  pub selector: Option<Selector>,
  pub no_padding: bool,
  pub children: Vec<T>,
}

#[derive(Debug)]
pub enum LayoutItem {
  Collection(Collection<Self>),
  Report(Report),
  /// recovered report header accepted for analysis but not encoding
  UnresolvedReport {
    direction: Option<Direction>,
    id: DraftReportId,
    no_padding: bool,
    children: Vec<FieldItem>,
  },
}

#[derive(Debug, Clone, Copy)]
pub enum DraftReportId {
  Unknown,
  Unnumbered,
  Numbered(i128),
}

#[derive(Debug)]
pub struct Report {
  pub direction: Direction,
  pub id: Option<i128>,
  pub no_padding: bool,
  pub children: Vec<FieldItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Direction {
  Input,
  Output,
  Feature,
}

impl Direction {
  pub fn name(self) -> &'static str {
    match self {
      Self::Input => "input",
      Self::Output => "output",
      Self::Feature => "feature",
    }
  }

  pub fn parse(token: &str) -> Option<Self> {
    Some(match token {
      "input" => Self::Input,
      "output" => Self::Output,
      "feature" => Self::Feature,
      _ => return None,
    })
  }
}

#[derive(Debug)]
pub enum FieldItem {
  Collection(Collection<Self>),
  Field(Field),
  Padding(i128),
}

#[derive(Debug)]
pub struct Field {
  pub kind: FieldKind,
  pub properties: Vec<Property>,
  pub selector: Selector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
  Variable,
  Array,
}

impl FieldKind {
  pub fn parse(token: &str) -> Option<Self> {
    Some(match token {
      "variable" => Self::Variable,
      "array" => Self::Array,
      _ => return None,
    })
  }
}

#[derive(Debug)]
pub enum Property {
  /// known property with a value missing from syntax recovery
  Unresolved(PropertyKind),
  Bits(i128),
  Count(i128),
  Unit(i128),
  PadTo(i128),
  Logical(Bounds<i128>),
  Physical(Bounds<i128>),
  UnitExponent(i128),
  NoPadding,
  Constant,
  Relative,
  Wrap,
  NonLinear,
  NoPreferred,
  Volatile,
  NullState,
  BufferedBytes,
  LegacyRange,
}

impl Property {
  pub fn name(&self) -> &'static str {
    self.kind().name()
  }

  pub fn kind(&self) -> PropertyKind {
    match self {
      Self::Unresolved(kind) => *kind,
      Self::Bits(_) => PropertyKind::Bits,
      Self::Count(_) => PropertyKind::Count,
      Self::Unit(_) => PropertyKind::Unit,
      Self::PadTo(_) => PropertyKind::PadTo,
      Self::Logical(_) => PropertyKind::Logical,
      Self::Physical(_) => PropertyKind::Physical,
      Self::UnitExponent(_) => PropertyKind::UnitExponent,
      Self::NoPadding => PropertyKind::NoPadding,
      Self::Constant => PropertyKind::Constant,
      Self::Relative => PropertyKind::Relative,
      Self::Wrap => PropertyKind::Wrap,
      Self::NonLinear => PropertyKind::NonLinear,
      Self::NoPreferred => PropertyKind::NoPreferred,
      Self::Volatile => PropertyKind::Volatile,
      Self::NullState => PropertyKind::NullState,
      Self::BufferedBytes => PropertyKind::BufferedBytes,
      Self::LegacyRange => PropertyKind::LegacyRange,
    }
  }
}

macro_rules! property_kinds {
  ($($variant:ident = $token:literal),* $(,)?) => {
    /// field property identity independent of value and source syntax
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum PropertyKind {
      $($variant,)*
    }

    impl PropertyKind {
      pub fn parse(token: &str) -> Option<Self> {
        match token {
          $($token => Some(Self::$variant),)*
          _ => None,
        }
      }

      pub fn name(self) -> &'static str {
        match self {
          $(Self::$variant => $token,)*
        }
      }

      /// whether this property applies to the field kind
      pub fn allows(self, field: FieldKind) -> bool {
        field != FieldKind::Array || !matches!(self, Self::LegacyRange | Self::NullState | Self::BufferedBytes)
      }
    }
  };
}

property_kinds! {
  Bits = "bits",
  Count = "count",
  Unit = "unit",
  PadTo = "pad_to",
  Logical = "logical",
  Physical = "physical",
  UnitExponent = "unit_exponent",
  NoPadding = "no_padding",
  Constant = "constant",
  Relative = "relative",
  Wrap = "wrap",
  NonLinear = "nonlinear",
  NoPreferred = "no_preferred",
  Volatile = "volatile",
  NullState = "null_state",
  BufferedBytes = "buffered_bytes",
  LegacyRange = "legacy_range",
}

#[derive(Debug)]
pub struct Bounds<T> {
  pub start: T,
  pub end: T,
}

#[derive(Debug)]
pub enum Selector {
  /// incomplete selector retained during syntax recovery
  Unresolved,
  OnPage {
    page: PageAtom,
    usages: Usages,
  },
  /// fully qualified `Usage` items that leave global `Usage Page` unchanged
  Qualified(Vec<(PageAtom, Atom)>),
}

#[derive(Debug)]
pub enum PageAtom {
  Checked(Atom),
  Raw(u16),
}

#[derive(Debug)]
pub enum Usages {
  One(Atom),
  List(Vec<Atom>),
  Range(Bounds<u16>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
  Application,
  Logical,
  Physical,
}

impl CollectionKind {
  pub fn parse(token: &str) -> Option<Self> {
    Some(match token {
      "application" => Self::Application,
      "logical" => Self::Logical,
      "physical" => Self::Physical,
      _ => return None,
    })
  }
}

#[derive(Debug)]
pub enum Exact {
  Collection {
    kind: CollectionKind,
    children: Vec<Self>,
  },
  Item {
    tag: ExactTag,
    width: ExactWidth,
    value: i128,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactWidth {
  U8,
  U16,
  U32,
}

impl ExactWidth {
  pub fn parse(token: &str) -> Option<Self> {
    Some(match token {
      "u8" => Self::U8,
      "u16" => Self::U16,
      "u32" => Self::U32,
      _ => return None,
    })
  }

  pub fn bits(self) -> u32 {
    match self {
      Self::U8 => 8,
      Self::U16 => 16,
      Self::U32 => 32,
    }
  }
}

macro_rules! exact_tags {
  ($($variant:ident = $token:literal),* $(,)?) => {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ExactTag {
      $($variant,)*
    }

    impl ExactTag {
      pub fn parse(token: &str) -> Option<Self> {
        match token {
          $($token => Some(Self::$variant),)*
          _ => None,
        }
      }

      pub fn name(self) -> &'static str {
        match self {
          $(Self::$variant => $token,)*
        }
      }
    }
  };
}

exact_tags! {
  UsagePage = "usage_page",
  Usage = "usage",
  UsageMin = "usage_min",
  UsageMax = "usage_max",
  LogicalMin = "logical_min",
  LogicalMax = "logical_max",
  ReportId = "report_id",
  ReportSize = "report_size",
  ReportCount = "report_count",
  Input = "input",
  Output = "output",
  Feature = "feature",
  PhysicalMin = "physical_min",
  PhysicalMax = "physical_max",
  UnitExponent = "unit_exponent",
  Unit = "unit",
}
