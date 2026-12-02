use std::collections::HashSet;
use std::fmt;
use std::num::{NonZeroU8, NonZeroU16};

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, Visitor};

use crate::serde::{Cased, Fixed, Float, Row, Section, present, spanned_group};

/// typed Waratah document in source order
///
/// deserialize JSON by default or use `Document::from_toml` for TOML
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub struct Document<const TOML: bool = false>(Row<Empty, Root<TOML>, TOML>);

impl<const TOML: bool> Document<TOML> {
  /// inspect the typed sections in source order
  pub fn sections(&self) -> &[Root<TOML>] {
    &self.0.items
  }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

// one schema for grouped sections and single-key `items` entries
macro_rules! sections {
  ($name:ident $(<$toml:ident>)? { $($tag:ident($value:ty) = $key:literal),+ $(,)? }) => {
    #[derive(Debug)]
    pub enum $name $(<const $toml: bool>)? {
      $($tag($value)),+
    }

    impl $(<const $toml: bool>)? Section for $name $(<$toml>)? {
      const NAMES: &'static [&'static str] = &[$($key),+];

      fn read_group<'de, A: MapAccess<'de>, const SPANNED: bool>(
        key: &str,
        map: &mut A,
        output: &mut Vec<(usize, Self)>,
      ) -> Result<(), A::Error> {
        match key {
          $($key => spanned_group::<_, _, _, SPANNED>(map, output, Self::$tag),)+
          _ => Err(de::Error::unknown_field(key, Self::NAMES)),
        }
      }

      fn read_item<'de, A: MapAccess<'de>>(key: &str, map: &mut A) -> Result<Self, A::Error> {
        match key {
          $($key => map.next_value().map(Self::$tag),)+
          _ => Err(de::Error::unknown_field(key, Self::NAMES)),
        }
      }
    }
  };
}

sections! {
  Root<TOML> {
    Settings(Cased<Settings>) = "settings",
    Unit(UnitDecl) = "unit",
    UsagePage(UsagePage<TOML>) = "usagePage",
    Application(Application<TOML>) = "applicationCollection",
  }
}

pub type UsagePage<const TOML: bool> = Row<UsagePageFields, UsageSection, TOML>;

pub type Application<const TOML: bool> = Row<ApplicationFields, ReportSection<TOML>, TOML>;

pub type Report<const TOML: bool> = Row<ReportFields, FieldSection<TOML>, TOML>;

pub type Collection<const TOML: bool> = Row<CollectionFields, FieldSection<TOML>, TOML>;

sections! {
  UsageSection {
    Usage(Cased<UsageDecl>) = "usage",
  }
}

sections! {
  ReportSection<TOML> {
    Input(Report<TOML>) = "inputReport",
    Output(Report<TOML>) = "outputReport",
    Feature(Report<TOML>) = "featureReport",
  }
}
sections! {
  FieldSection<TOML> {
    Physical(Collection<TOML>) = "physicalCollection",
    Logical(Collection<TOML>) = "logicalCollection",
    Variable(Cased<Variable>) = "variableItem",
    Array(Cased<Array>) = "arrayItem",
    Padding(Cased<Padding>) = "paddingItem",
  }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Settings {
  #[serde(deserialize_with = "present")]
  pub packing_in_bytes: Option<u8>,
  #[serde(deserialize_with = "present")]
  pub optimize: Option<bool>,
  #[serde(deserialize_with = "present")]
  pub permit_custom_variable_item_size: Option<bool>,
  #[serde(deserialize_with = "present")]
  pub generate_cpp: Option<bool>,
  #[serde(deserialize_with = "present")]
  pub output_format: Option<OutputFormat>,
  #[serde(deserialize_with = "present")]
  pub cpp_descriptor_name: Option<String>,
  #[serde(deserialize_with = "present")]
  pub cpp_descriptor_variable_modifier: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
pub enum OutputFormat {
  Cpp,
  CppMacro,
  PlainText,
}

impl TryFrom<String> for OutputFormat {
  type Error = String;

  fn try_from(value: String) -> Result<Self, Self::Error> {
    match value.as_str() {
      "Cpp" => Ok(Self::Cpp),
      "CppMacro" => Ok(Self::CppMacro),
      "PlainText" => Ok(Self::PlainText),
      _ => Err(format!("unknown `outputFormat` value `{value}`")),
    }
  }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UsagePageFields {
  #[serde(default, deserialize_with = "present")]
  pub id: Option<NonZeroU16>,
  #[serde(default, deserialize_with = "present")]
  pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UsageDecl {
  pub id: NonZeroU16,
  pub name: String,
  pub types: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ApplicationFields {
  pub usage: UsageReference<2>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ReportFields {
  #[serde(default, deserialize_with = "present")]
  pub id: Option<NonZeroU8>,
  #[serde(default, deserialize_with = "present")]
  pub name: Option<String>,
  #[serde(default, deserialize_with = "present")]
  pub usage_relation: Option<UsageReference<2>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CollectionFields {
  #[serde(default, deserialize_with = "present")]
  pub usage: Option<UsageReference<2>>,
  #[serde(default, deserialize_with = "present")]
  pub usage_transform: Option<UsageReference<3>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Variable {
  #[serde(default, deserialize_with = "present")]
  pub usage: Option<UsageReference<2>>,
  #[serde(default, deserialize_with = "present")]
  pub usage_range: Option<UsageReference<3>>,
  #[serde(default, deserialize_with = "present")]
  pub usage_transform: Option<UsageReference<3>>,
  #[serde(default, deserialize_with = "present")]
  pub logical_value_range: Option<LogicalRange>,
  #[serde(default, deserialize_with = "present")]
  pub physical_value_range: Option<Fixed<i32, 2>>,
  #[serde(default, deserialize_with = "present")]
  pub size_in_bits: Option<NonZeroU8>,
  #[serde(default, deserialize_with = "present")]
  pub count: Option<NonZeroU16>,
  #[serde(default, deserialize_with = "present")]
  pub report_flags: Option<Vec<String>>,
  #[serde(default, deserialize_with = "present")]
  pub unit: Option<String>,
  #[serde(default, deserialize_with = "present")]
  pub usage_unit_multiplier: Option<Float>,
  #[serde(default, deserialize_with = "present")]
  pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Array {
  #[serde(default, deserialize_with = "present")]
  pub usages: Option<Vec<UsageReference<2>>>,
  #[serde(default, deserialize_with = "present")]
  pub usage_range: Option<UsageReference<3>>,
  #[serde(default, deserialize_with = "present")]
  pub count: Option<NonZeroU16>,
  #[serde(default, deserialize_with = "present")]
  pub report_flags: Option<Vec<String>>,
  #[serde(default, deserialize_with = "present")]
  pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Padding {
  pub size_in_bits: NonZeroU8,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum UsageReference<const N: usize> {
  Names(Fixed<String, N>),
  Ids(Fixed<NonZeroU16, N>),
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum LogicalRange {
  Numeric(Fixed<i32, 2>),
  Mode(String),
}

#[derive(Debug)]
pub struct UnitDecl {
  pub name: String,
  pub dimensions: Vec<(String, Fixed<Float, 2>)>,
}

impl<'de> Deserialize<'de> for UnitDecl {
  fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
    struct UnitVisitor;

    impl<'de> Visitor<'de> for UnitVisitor {
      type Value = UnitDecl;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a unit declaration")
      }

      fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UnitDecl, A::Error> {
        let mut name = None;

        let mut dimensions = Vec::new();

        let mut seen = HashSet::new();

        while let Some(key) = map.next_key::<String>()? {
          // preserve case in user-defined dimensions but not reserved `name`
          if key.eq_ignore_ascii_case("name") {
            if name.is_some() {
              return Err(de::Error::duplicate_field("name"));
            }

            name = Some(map.next_value()?);
          } else {
            if !seen.insert(key.clone()) {
              return Err(de::Error::custom(format!("duplicate dimension `{key}`")));
            }

            dimensions.push((key, map.next_value()?));
          }
        }

        Ok(UnitDecl {
          name: name.ok_or_else(|| de::Error::missing_field("name"))?,
          dimensions,
        })
      }
    }

    d.deserialize_map(UnitVisitor)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn adapter_classifies_mixed_case_keys() {
    let document = Document::from_toml("[[SeTTings]]\nOpTiMiZe = false").unwrap();
    let [Root::Settings(Cased(settings))] = document.sections() else {
      panic!("expected one `settings` section");
    };

    assert_eq!(settings.optimize, Some(false));
  }
}
