use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use super::model::{CollectionKind, FieldKind, PageDecl, UsageDecl};
use super::validate::{DeclarationKind, Recovery};
use super::{Atom, Location, Step, ValidationError, ValidationFailure};
use crate::generated::{self, USAGE_PAGES, UsageGenerator, UsageKind};

/// usage context shared by validation and completion
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
  Application,
  Logical,
  Physical,
  Variable,
  Array,
}

impl Context {
  pub fn allows(self, kinds: &[UsageKind]) -> bool {
    use UsageKind::*;

    kinds.iter().any(|kind| match self {
      Self::Application => matches!(kind, Ca),
      Self::Logical => matches!(kind, Cl | Nary | Um | Us),
      Self::Physical => matches!(kind, Cp | Um | Us),
      Self::Variable => matches!(kind, Lc | Ooc | Mc | Osc | Rtc | Sel | Sv | Sf | Dv | Df | BufferedBytes | Nary | Um),
      Self::Array => matches!(kind, Sel | Nary),
    })
  }

  pub fn name(self) -> &'static str {
    match self {
      Self::Application => "an application collection",
      Self::Logical => "a logical collection",
      Self::Physical => "a physical collection",
      Self::Variable => "a variable field",
      Self::Array => "an array field",
    }
  }
}

impl From<CollectionKind> for Context {
  fn from(kind: CollectionKind) -> Self {
    match kind {
      CollectionKind::Application => Self::Application,
      CollectionKind::Logical => Self::Logical,
      CollectionKind::Physical => Self::Physical,
    }
  }
}

impl From<FieldKind> for Context {
  fn from(kind: FieldKind) -> Self {
    match kind {
      FieldKind::Variable => Self::Variable,
      FieldKind::Array => Self::Array,
    }
  }
}

/// usage kind codes accepted by `kinds(...)`
pub const USAGE_KINDS: &[(&str, UsageKind)] = {
  use UsageKind::*;

  &[
    ("LC", Lc),
    ("OOC", Ooc),
    ("MC", Mc),
    ("OSC", Osc),
    ("RTC", Rtc),
    ("Sel", Sel),
    ("SV", Sv),
    ("SF", Sf),
    ("DV", Dv),
    ("DF", Df),
    ("BufferedBytes", BufferedBytes),
    ("NAry", Nary),
    ("CA", Ca),
    ("CL", Cl),
    ("CP", Cp),
    ("US", Us),
    ("UM", Um),
  ]
};

pub fn parse_kind(token: &str) -> Option<UsageKind> {
  USAGE_KINDS.iter().find_map(|&(code, kind)| code.eq_ignore_ascii_case(token).then_some(kind))
}

#[derive(Debug)]
struct StandardPage {
  page: &'static generated::UsagePage,
  names: HashMap<String, u16>,
  usages: BTreeMap<u16, &'static generated::Usage>,
}

struct StandardCatalog {
  names: HashMap<String, u16>,
  pages: BTreeMap<u16, StandardPage>,
}

static STANDARD: LazyLock<StandardCatalog> = LazyLock::new(|| StandardCatalog {
  names: USAGE_PAGES.iter().map(|page| (name_key(page.name), page.id)).collect(),
  pages: USAGE_PAGES
    .iter()
    .map(|page| {
      (page.id, StandardPage {
        page,
        names: page.usages.iter().map(|usage| (name_key(usage.name), usage.id)).collect(),
        usages: page.usages.iter().map(|usage| (usage.id, usage)).collect(),
      })
    })
    .collect(),
});

fn name_key(name: &str) -> String {
  name.to_lowercase()
}

#[derive(Debug, Default)]
pub struct Catalog {
  names: HashMap<String, u16>,
  pages: BTreeMap<u16, CustomPage>,
}

#[derive(Debug)]
struct CustomPage {
  name: String,
  name_location: Location,
  names: HashMap<String, u16>,
  usages: BTreeMap<u16, CustomUsage>,
}

#[derive(Debug)]
struct CustomUsage {
  name: String,
  kinds: Vec<UsageKind>,
  name_location: Location,
}

/// view of a built-in, extended, or document-local usage page
#[derive(Debug, Clone, Copy)]
pub struct Page<'a> {
  pub id: u16,
  pub name: &'a str,
  standard: Option<&'static StandardPage>,
  custom: Option<&'a CustomPage>,
}

/// explicit usage rather than a member of a generated family
#[derive(Debug, Clone, Copy)]
pub struct Usage<'a> {
  pub id: u16,
  pub name: &'a str,
  pub kinds: &'a [UsageKind],
}

pub struct ResolvedUsage<'a> {
  pub id: u16,
  pub name: Cow<'a, str>,
  pub kinds: &'a [UsageKind],
  pub document_local: bool,
}

impl<'a> Page<'a> {
  pub fn usages(&self) -> impl Iterator<Item = Usage<'a>> {
    let standard = self.standard.into_iter().flat_map(|page| page.usages.values()).map(|usage| Usage {
      id: usage.id,
      name: usage.name,
      kinds: usage.kinds,
    });

    let custom = self.custom.into_iter().flat_map(|page| &page.usages).map(|(&id, usage)| Usage {
      id,
      name: &usage.name,
      kinds: &usage.kinds,
    });

    standard.chain(custom)
  }

  pub fn generator(&self) -> Option<&UsageGenerator> {
    self.standard?.page.generator.as_ref()
  }

  pub fn is_document_local(&self) -> bool {
    self.standard.is_none()
  }

  pub fn usage(&self, atom: &Atom) -> Option<ResolvedUsage<'a>> {
    let id = self.candidate_id(atom)?;

    if let Some((usage, declaration)) = self.explicit(id) {
      return Some(ResolvedUsage {
        id,
        name: usage.name.into(),
        kinds: usage.kinds,
        document_local: declaration.is_some(),
      });
    }

    let family = self.generator()?;

    (family.start_id..=family.end_id).contains(&id).then(|| ResolvedUsage {
      id,
      name: format!("{} {id}", family.name_prefix).into(),
      kinds: family.kinds,
      document_local: false,
    })
  }

  fn explicit_id(&self, key: &str) -> Option<u16> {
    self
      .standard
      .and_then(|page| page.names.get(key))
      .or_else(|| self.custom.and_then(|page| page.names.get(key)))
      .copied()
  }

  fn explicit(&self, id: u16) -> Option<(Usage<'a>, Option<&'a Location>)> {
    if let Some(usage) = self.standard.and_then(|page| page.usages.get(&id)) {
      return Some((
        Usage {
          id,
          name: usage.name,
          kinds: usage.kinds,
        },
        None,
      ));
    }

    let usage = self.custom?.usages.get(&id)?;

    Some((
      Usage {
        id,
        name: &usage.name,
        kinds: &usage.kinds,
      },
      Some(&usage.name_location),
    ))
  }

  pub fn kinds_for_id(&self, id: u16) -> Option<&'a [UsageKind]> {
    if let Some((usage, _)) = self.explicit(id) {
      return Some(usage.kinds);
    }

    let generator = self.generator()?;
    (generator.start_id..=generator.end_id).contains(&id).then_some(generator.kinds)
  }

  fn candidate_id(&self, atom: &Atom) -> Option<u16> {
    Some(match atom {
      Atom::Id(id) => *id,
      Atom::Name(name) => {
        let key = name_key(name);

        if let Some(id) = self.explicit_id(&key) {
          id
        } else {
          let (prefix, number) = key.rsplit_once(' ')?;

          if prefix != name_key(self.generator()?.name_prefix) || !number.bytes().all(|c| c.is_ascii_digit()) {
            return None;
          }

          number.parse().ok()?
        }
      },
    })
  }

  pub fn kinds(&self, atom: &Atom) -> Option<&'a [UsageKind]> {
    self.kinds_for_id(self.candidate_id(atom)?)
  }
}

impl Catalog {
  pub fn pages(&self) -> impl Iterator<Item = Page<'_>> {
    STANDARD
      .pages
      .keys()
      .copied()
      .chain(self.pages.keys().copied().filter(|id| !STANDARD.pages.contains_key(id)))
      .filter_map(|id| self.by_id(id))
  }

  pub fn page(&self, atom: &Atom) -> Option<Page<'_>> {
    let id = match atom {
      Atom::Name(name) => self.named_id(&name_key(name))?,
      Atom::Id(id) => *id,
    };
    self.by_id(id)
  }

  fn by_id(&self, id: u16) -> Option<Page<'_>> {
    let standard = STANDARD.pages.get(&id);
    let custom = self.pages.get(&id);

    let name = standard.map(|index| index.page.name).or_else(|| custom.map(|page| page.name.as_str()))?;

    Some(Page {
      id,
      name,
      standard,
      custom,
    })
  }

  fn named_id(&self, key: &str) -> Option<u16> {
    STANDARD.names.get(key).or_else(|| self.names.get(key)).copied()
  }

  pub fn build(pages: &[PageDecl], failures: &mut Vec<ValidationFailure>) -> Self {
    Self::build_recovered(pages, failures, None)
  }

  pub(crate) fn build_recovered(
    pages: &[PageDecl],
    failures: &mut Vec<ValidationFailure>,
    recovery: Option<&Recovery>,
  ) -> Self {
    let mut catalog = Self::default();
    let root = Location::default();

    for (index, PageDecl { id, name, usages }) in pages.iter().enumerate() {
      let page = root.child(Step::Page(index));

      if usages.is_empty() && recovery.and_then(|recovery| recovery.missing_child_index(&page)).is_none() {
        failures.push(ValidationFailure::new(ValidationError::EmptyUsagePage, page.clone()));
      }

      let candidates = usages
        .iter()
        .enumerate()
        .filter_map(|(index, usage)| usage_candidate(usage, &page.child(Step::Usage(index)), failures))
        .collect::<Vec<_>>();

      if let Some(id) = custom_id(*id, page.child(Step::Id), DeclarationKind::Page, failures) {
        catalog.extend_page(id, name, page.child(Step::Name), candidates, failures);
      }
    }

    catalog
  }

  fn extend_page(
    &mut self,
    id: u16,
    name: &str,
    name_location: Location,
    candidates: Vec<(u16, CustomUsage)>,
    failures: &mut Vec<ValidationFailure>,
  ) {
    let key = name_key(name);

    let claimed_name = self.named_id(&key);
    let existing = self.by_id(id);

    if let Some(conflict) = existing
      .filter(|_| claimed_name != Some(id))
      .or_else(|| claimed_name.filter(|&other| other != id).and_then(|other| self.by_id(other)))
    {
      failures.push(
        ValidationFailure::new(
          ValidationError::PageCollision {
            name: conflict.name.to_owned(),
            id: conflict.id,
          },
          name_location,
        )
        .with_related(conflict.custom.map(|page| page.name_location.clone())),
      );

      return;
    }

    if existing.is_some_and(|page| page.generator().is_some()) {
      failures.push(ValidationFailure::new(ValidationError::GeneratedPageOverlay, name_location));

      return;
    }

    self.names.insert(key, id);

    self.pages.entry(id).or_insert_with(|| CustomPage {
      name: name.to_owned(),
      name_location,
      names: HashMap::new(),
      usages: BTreeMap::new(),
    });

    for (usage_id, usage) in candidates {
      let page = self.by_id(id).expect("inserted page");

      let key = name_key(&usage.name);
      let claimed_name = page.explicit_id(&key);

      let conflict = page.explicit(usage_id).or_else(|| claimed_name.and_then(|existing| page.explicit(existing)));

      if let Some((other, related)) = conflict {
        let same_entry = other.id == usage_id && claimed_name == Some(usage_id);

        let same_kinds =
          usage.kinds.len() == other.kinds.len() && usage.kinds.iter().all(|kind| other.kinds.contains(kind));

        let name = other.name.to_owned();
        let id = other.id;
        let error = if same_entry && !same_kinds {
          ValidationError::IncompatibleUsageKinds { name, id }
        } else {
          ValidationError::UsageCollision { name, id }
        };

        failures.push(ValidationFailure::new(error, usage.name_location).with_related(related.cloned()));
        continue;
      }

      let page = self.pages.get_mut(&id).expect("inserted overlay");

      page.names.insert(key, usage_id);
      page.usages.insert(usage_id, usage);
    }
  }
}

fn custom_id(
  id: i128,
  location: Location,
  declaration: DeclarationKind,
  failures: &mut Vec<ValidationFailure>,
) -> Option<u16> {
  let value = u16::try_from(id).ok().filter(|&value| value != 0);

  if value.is_none() {
    failures.push(ValidationFailure::new(ValidationError::CustomIdOutOfRange { declaration }, location));
  }

  value
}

fn usage_candidate(
  usage: &UsageDecl,
  location: &Location,
  failures: &mut Vec<ValidationFailure>,
) -> Option<(u16, CustomUsage)> {
  let UsageDecl { id, name, kinds } = usage;
  let id = custom_id(*id, location.child(Step::Id), DeclarationKind::Usage, failures);

  if kinds.is_empty() {
    failures.push(ValidationFailure::new(ValidationError::MissingUsageKinds, location.clone()));
    return None;
  }

  let mut duplicate = false;
  let mut first = HashMap::new();

  for (index, kind) in kinds.iter().enumerate() {
    let previous = *first.entry(std::mem::discriminant(kind)).or_insert(index);
    if previous != index {
      duplicate = true;
      failures.push(
        ValidationFailure::new(ValidationError::DuplicateUsageKind, location.child(Step::UsageKind(index)))
          .with_related(Some(location.child(Step::UsageKind(previous)))),
      );
    }
  }

  if duplicate {
    return None;
  }

  Some((id?, CustomUsage {
    name: name.clone(),
    kinds: kinds.clone(),
    name_location: location.child(Step::Name),
  }))
}
