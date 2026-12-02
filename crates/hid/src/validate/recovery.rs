use std::collections::{HashMap, HashSet};

use crate::Location;

/// information lost during recovery rather than omitted by the author
#[derive(Debug, Default)]
pub struct Recovery {
  pub incomplete: bool,
  missing_children: HashMap<Location, usize>,
  incomplete_properties: HashSet<Location>,
}

impl Recovery {
  pub fn new(incomplete: bool) -> Self {
    Self {
      incomplete,
      ..Self::default()
    }
  }

  /// index before which recovery may have lost a child, including the end of the list
  pub fn mark_missing_child(&mut self, parent: &Location, before_index: usize) {
    self.incomplete = true;
    let index = self.missing_children.entry(parent.clone()).or_insert(before_index);
    *index = (*index).min(before_index);
  }

  pub fn mark_incomplete_properties(&mut self, field: &Location) {
    self.incomplete = true;
    self.incomplete_properties.insert(field.clone());
  }

  pub(crate) fn missing_child_index(&self, parent: &Location) -> Option<usize> {
    self.missing_children.get(parent).copied()
  }

  pub(crate) fn has_incomplete_properties(&self, field: &Location) -> bool {
    self.incomplete_properties.contains(field)
  }
}
