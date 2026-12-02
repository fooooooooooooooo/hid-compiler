use std::collections::HashMap;

use crate::ConversionError as Error;
use crate::document::UnitDecl;
use crate::serde::{Fixed, Float};

// system masks use HID wire codes as bit positions in Waratah preference order
const SI_LINEAR: u8 = 1 << 1;
const SI_ROTATION: u8 = 1 << 2;
const ENGLISH_LINEAR: u8 = 1 << 3;
const ENGLISH_ROTATION: u8 = 1 << 4;
const SI: u8 = SI_LINEAR | SI_ROTATION;
const ENGLISH: u8 = ENGLISH_LINEAR | ENGLISH_ROTATION;
const ALL: u8 = SI | ENGLISH;
const NONE: u8 = 1;

#[derive(Clone, Copy)]
struct Unit {
  // nibbles follow HID order: length, mass, time, temperature, current, and luminous intensity
  dimensions: [i64; 6],
  systems: u8,
  scale: f64,
}

impl Unit {
  fn empty(systems: u8) -> Self {
    Self {
      dimensions: [0; 6],
      systems,
      scale: 1.0,
    }
  }

  fn code(self) -> i128 {
    self
      .dimensions
      .iter()
      .enumerate()
      .fold(i128::from(self.systems.trailing_zeros()), |code, (index, dimension)| {
        code | (i128::from(dimension & 0xF) << (4 * (index + 1)))
      })
  }
}

/// pinned Waratah base units followed by document units in declaration order
pub struct Units(HashMap<String, Unit>);

impl Default for Units {
  fn default() -> Self {
    let mut units = HashMap::from([("none".to_owned(), Unit::empty(NONE))]);

    for (name, index, systems) in [
      ("centimeter", 0, SI_LINEAR),
      ("radians", 0, SI_ROTATION),
      ("inch", 0, ENGLISH_LINEAR),
      ("degrees", 0, ENGLISH_ROTATION),
      ("gram", 1, SI),
      ("slug", 1, ENGLISH),
      ("second", 2, ALL),
      ("kelvin", 3, SI),
      ("fahrenheit", 3, ENGLISH),
      ("ampere", 4, ALL),
      ("candela", 5, ALL),
    ] {
      let mut unit = Unit::empty(systems);

      unit.dimensions[index] = 1;
      units.insert(name.to_owned(), unit);
    }

    Self(units)
  }
}

impl Units {
  pub fn declare(&mut self, declaration: &UnitDecl) -> Result<(), Error> {
    let name = &declaration.name;

    if name.is_empty() || name.chars().any(|c| !(c.is_alphanumeric() || c.is_whitespace() || ":-\\/_".contains(c))) {
      return Err(Error::invalid(format!("invalid unit name `{name}`")));
    }

    if self.0.contains_key(name) {
      return Err(Error::invalid(format!("duplicate unit name `{name}`")));
    }

    if declaration.dimensions.is_empty() {
      return Err(Error::invalid("unit requires at least one dimension"));
    }

    let mut output = Unit::empty(ALL);

    for (key, Fixed([Float(scale), Float(exponent)])) in &declaration.dimensions {
      let base = self.get(key)?;

      if exponent_of_ten(*scale).is_none() {
        return Err(Error::expected(key, "a floating-point power-of-ten multiplier"));
      }

      if exponent.fract() != 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(exponent) || *exponent == 0.0
      {
        return Err(Error::expected(key, "a nonzero floating-point exponent that fits in `i32` without rounding"));
      }

      let exponent = *exponent as i64;

      if base.systems == NONE {
        return Err(Error::invalid("cannot use `none` as a unit dimension"));
      }

      output.systems &= base.systems;
      if output.systems == 0 {
        return Err(Error::invalid("unit dimensions must share a unit system"));
      }

      for (result, base) in output.dimensions.iter_mut().zip(base.dimensions) {
        *result = result.checked_add(base * exponent).ok_or_else(|| Error::invalid("unit dimension overflow"))?;
      }
      // match `HidUnit.TryAddDimension` by raising inherited scale to absolute exponent
      // apply supplied scale once and validate product last
      output.scale *= base.scale.powf(exponent.abs() as f64) * scale;
    }

    if output.dimensions.iter().any(|e| !(-8..=7).contains(e)) {
      return Err(Error::invalid("unit dimension exponents must fit in `-8..=7`"));
    }

    scale_exponent(output.scale, "combined unit multiplier")?;
    self.0.insert(name.to_owned(), output);

    Ok(())
  }

  pub fn resolve(&self, name: &str) -> Result<(i128, i128), Error> {
    let unit = self.get(name)?;
    Ok((unit.code(), scale_exponent(unit.scale, "unit multiplier")?))
  }

  fn get(&self, name: &str) -> Result<Unit, Error> {
    self.0.get(name).copied().ok_or_else(|| Error::invalid(format!("unknown unit `{name}`")))
  }
}

pub fn multiplier(value: f64) -> Result<i128, Error> {
  scale_exponent(value, "usageUnitMultiplier")
}

fn scale_exponent(value: f64, key: &str) -> Result<i128, Error> {
  let exponent = exponent_of_ten(value).ok_or_else(|| Error::expected(key, "a floating-point power of ten"))?;

  if !(-8..=7).contains(&exponent) {
    return Err(Error::expected(key, "a value from `1e-8` to `1e7`"));
  }

  Ok(exponent.into())
}

fn exponent_of_ten(value: f64) -> Option<i32> {
  if value == 1.0 {
    return Some(0);
  }

  if !value.is_finite() || value <= 0.0 {
    return None;
  }
  // match `DoubleExtension` by testing mantissa after invariant `E15` formatting
  let scientific = format!("{value:.15e}");

  let (mantissa, exponent) = scientific.split_once('e')?;

  if mantissa == "1.000000000000000" { exponent.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn declare(units: &mut Units, source: &str) -> Result<(), Error> {
    let unit = toml::from_str(source).expect("valid unit fixture");
    units.declare(&unit)
  }

  #[test]
  fn units_use_exact_names_and_preserve_case_distinctions_in_dimensions() {
    let mut units = Units::default();
    declare(&mut units, "NAME = 'Meter'\ncentimeter = [100.0, 1.0]").unwrap();
    declare(&mut units, "name = 'meter'\ncentimeter = [100.0, 1.0]").unwrap();
    declare(&mut units, "name = 'scalar'\nMeter = [1.0, 1.0]\nmeter = [1.0, -1.0]").unwrap();

    assert_eq!(units.resolve("scalar").unwrap(), (0x01, 4));
  }

  #[test]
  fn units_reject_incompatible_systems() {
    let mut units = Units::default();

    assert!(declare(&mut units, "name = 'mixed'\ncentimeter = [1.0, 1.0]\ndegrees = [1.0, 1.0]").is_err());
  }

  #[test]
  fn units_use_the_upstream_scientific_mantissa_check() {
    assert_eq!(multiplier(1.0000000000000004).unwrap(), 0);
    assert!(multiplier(1.000000000000001).is_err());
  }
}
