//! source-independent HID descriptor model and compiler

pub use self::model::Atom;
pub use self::validate::{BuildError, ValidationError, ValidationFailure};

pub mod catalog;
mod encode;
pub mod generated;
pub mod model;
mod numbers;
pub mod validate;

/// descriptor location independent of source coordinates
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Location(Vec<Step>);

impl Location {
  pub fn child(&self, step: Step) -> Self {
    let mut path = self.0.clone();
    path.push(step);
    Self(path)
  }

  pub fn parent(&self) -> Option<Self> {
    self.0.split_last().map(|(_, parent)| Self(parent.to_vec()))
  }

  pub fn steps(&self) -> &[Step] {
    &self.0
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
  Page(usize),
  Usage(usize),
  Application(usize),
  Child(usize),
  Name,
  Id,
  Kind,
  UsageKind(usize),
  NoPadding,
  Direction,
  Selector,
  UsagePage,
  SelectUsage(usize),
  Property(usize),
  Value,
  Start,
  End,
}
