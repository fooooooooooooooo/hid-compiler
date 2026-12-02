//! checked layout numbers kept separate from raw values in the source model

use std::fmt;
use std::num::{NonZeroU8, NonZeroU32};

use crate::model::Direction;

pub type ReportKey = (Direction, Option<ReportId>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReportId(NonZeroU8);

impl ReportId {
  pub fn from_raw(raw: i128) -> Option<Self> {
    NonZeroU8::new(u8::try_from(raw).ok()?).map(Self)
  }

  pub fn get(self) -> u8 {
    self.0.get()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldWidth(NonZeroU32);

impl FieldWidth {
  pub const MAX: Self = Self(NonZeroU32::MAX);

  pub fn from_raw(raw: i128) -> Option<Self> {
    NonZeroU32::new(u32::try_from(raw).ok()?).map(Self)
  }

  pub fn get(self) -> u32 {
    self.0.get()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ElementCount(NonZeroU32);

impl ElementCount {
  pub const MAX: Self = Self(NonZeroU32::MAX);
  pub const ONE: Self = Self(NonZeroU32::MIN);

  pub fn from_raw(raw: i128) -> Option<Self> {
    Self::new(u32::try_from(raw).ok()?)
  }

  pub fn from_len(len: usize) -> Option<Self> {
    Self::new(u32::try_from(len).ok()?)
  }

  pub fn from_range(start: u16, end: u16) -> Option<Self> {
    Self::new(u32::from(end.checked_sub(start)?) + 1)
  }

  pub fn get(self) -> u32 {
    self.0.get()
  }

  pub fn checked_add(self, other: Self) -> Option<Self> {
    Self::new(self.get().checked_add(other.get())?)
  }

  fn new(value: u32) -> Option<Self> {
    NonZeroU32::new(value).map(Self)
  }
}

/// payload length or offset excluding report ID byte
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct PayloadBits(u64);

impl PayloadBits {
  pub const BYTE: Self = Self(8);
  pub const ZERO: Self = Self(0);

  pub fn from_raw(raw: i128) -> Option<Self> {
    u64::try_from(raw).ok().map(Self)
  }

  pub fn explicit_padding(raw: i128) -> Option<Self> {
    Self::from_raw(raw).filter(|&bits| bits != Self::ZERO)
  }

  pub fn get(self) -> u64 {
    self.0
  }

  pub fn field(width: FieldWidth, count: ElementCount) -> Self {
    // product of two `u32` values fits in `u64`
    Self(u64::from(width.get()) * u64::from(count.get()))
  }

  pub fn checked_add(self, other: Self) -> Option<Self> {
    self.0.checked_add(other.0).map(Self)
  }

  pub fn checked_sub(self, other: Self) -> Option<Self> {
    self.0.checked_sub(other.0).map(Self)
  }

  pub fn is_byte_aligned(self) -> bool {
    self.0.is_multiple_of(Self::BYTE.0)
  }

  pub fn byte_padding(self) -> Self {
    let byte = Self::BYTE.0;
    Self((byte - self.0 % byte) % byte)
  }
}

impl fmt::Display for PayloadBits {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(f)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn payload_math_uses_full_width_and_checks_accumulation() {
    let count = ElementCount::from_raw(i128::from(u32::MAX)).unwrap();
    let bits = PayloadBits::field(FieldWidth::MAX, count);

    assert_eq!(bits.get(), u64::from(u32::MAX).pow(2));

    let full = PayloadBits::from_raw(i128::from(u64::MAX)).unwrap();

    assert!(full.checked_add(full.byte_padding()).is_none());
  }
}
