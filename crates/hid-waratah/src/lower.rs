use std::collections::HashSet;

use hid::catalog::{Catalog, Context, Page, parse_kind};
use hid::model::{
  Bounds, Collection, CollectionKind, Descriptor, DescriptorBuilder, Direction, Field, FieldItem, FieldKind,
  LayoutItem, PageAtom, PageDecl, Property, Report, Selector, Structured, UsageDecl, Usages,
};
use hid::{Atom, BuildError};

use crate::ConversionError as Error;
use crate::document::{
  self, Array, Document, FieldSection, LogicalRange, ReportSection, Root, Settings, UsageReference, UsageSection,
  Variable,
};
use crate::serde::{Cased, Fixed, Float};
use crate::units::Units;

impl<const TOML: bool> TryFrom<Document<TOML>> for Descriptor {
  type Error = Error;

  fn try_from(document: Document<TOML>) -> Result<Self, Self::Error> {
    let mut ctx = Lowering {
      catalog: Catalog::default(),
      units: Units::default(),
      packing: 0,
      permit_width: false,
      ids: [[false; 256]; 3],
    };

    let mut output = Structured {
      optimize: true,
      no_padding: false,
      pages: Vec::new(),
      applications: Vec::new(),
    };

    let mut has_settings = false;

    for item in document.sections() {
      match item {
        Root::Settings(_) if has_settings => return Err(Error::invalid("duplicate `settings` section")),
        Root::Settings(Cased(settings)) => {
          has_settings = true;
          ctx.settings(settings, &mut output)?;
        },
        Root::Unit(unit) => ctx.units.declare(unit)?,
        Root::UsagePage(page) => ctx.page_decl(page, &mut output.pages)?,
        Root::Application(app) => output.applications.push(ctx.application(app)?),
      }
    }

    if output.applications.is_empty() {
      return Err(Error::invalid("missing `applicationCollection` section"));
    }

    Ok(DescriptorBuilder::structured(output).build()?)
  }
}

struct Lowering {
  catalog: Catalog,
  units: Units,
  packing: i128,
  permit_width: bool,
  ids: [[bool; 256]; 3],
}

type Relation = (u16, u16);

impl Lowering {
  fn settings(&mut self, settings: &Settings, output: &mut Structured) -> Result<(), Error> {
    if let Some(packing) = settings.packing_in_bytes {
      if !matches!(packing, 1 | 2 | 4) {
        return Err(Error::expected("packingInBytes", "1, 2, or 4"));
      }

      if !output.applications.is_empty() {
        return Err(Error::Unsupported("unsupported `packingInBytes` after `applicationCollection`".into()));
      }

      self.packing = i128::from(packing);
    }

    output.optimize = settings.optimize.unwrap_or(true);
    self.permit_width = settings.permit_custom_variable_item_size.unwrap_or(false);
    // these options affect generated text only
    if settings.generate_cpp.is_some() && settings.output_format.is_some() {
      return Err(Error::invalid("cannot combine `generateCpp` and `outputFormat`"));
    }

    for (key, label) in [
      ("cppDescriptorName", &settings.cpp_descriptor_name),
      ("cppDescriptorVariableModifier", &settings.cpp_descriptor_variable_modifier),
    ] {
      if label.as_ref().is_some_and(|val| val.is_empty() || !val.chars().all(char::is_alphanumeric)) {
        return Err(Error::expected(key, "a nonempty alphanumeric string"));
      }
    }

    Ok(())
  }

  fn page_decl<const TOML: bool>(
    &mut self,
    row: &document::UsagePage<TOML>,
    pages: &mut Vec<PageDecl>,
  ) -> Result<(), Error> {
    let (id, name) = match (row.fields.id, row.fields.name.as_deref()) {
      (Some(id), Some(name)) => (id.get(), label(name, "name")?.to_owned()),
      (Some(id), None) => {
        let page = self.resolve_page(&Atom::Id(id.get()))?;
        (page.id, page.name.to_owned())
      },
      (None, Some(name)) => {
        let page = self.resolve_page(&Atom::Name(label(name, "name")?.to_owned()))?;
        (page.id, page.name.to_owned())
      },
      (None, None) => return Err(Error::invalid("expected `id` or `name` in `usagePage`")),
    };

    let mut usages = Vec::new();

    for UsageSection::Usage(Cased(usage)) in &row.items {
      let id = i128::from(usage.id.get());

      let name = label(&usage.name, "name")?.to_owned();

      let kinds = usage
        .types
        .iter()
        .map(|kind| parse_kind(kind).ok_or_else(|| Error::invalid(format!("unknown usage type `{kind}`"))))
        .collect::<Result<Vec<_>, _>>()?;

      usages.push(UsageDecl { id, name, kinds });
    }

    pages.push(PageDecl {
      id: i128::from(id),
      name,
      usages,
    });

    let mut failures = Vec::new();

    self.catalog = Catalog::build(pages, &mut failures);

    if !failures.is_empty() {
      return Err(BuildError { failures }.into());
    }

    Ok(())
  }

  fn application<const TOML: bool>(
    &mut self,
    row: &document::Application<TOML>,
  ) -> Result<Collection<LayoutItem>, Error> {
    let kind = CollectionKind::Application;

    let app_selector = self.single(&row.fields.usage, kind.into())?;

    if row.items.is_empty() {
      return Err(Error::invalid("missing report in `applicationCollection`"));
    }
    // assign report IDs before grouping by `Sensors` relation to preserve source order
    // match `ApplicationCollectionModule` by ordering groups by first appearance
    let mut groups: Vec<(Option<Relation>, Vec<LayoutItem>)> = Vec::new();

    for child in &row.items {
      let (direction, child) = match child {
        ReportSection::Input(child) => (Direction::Input, child),
        ReportSection::Output(child) => (Direction::Output, child),
        ReportSection::Feature(child) => (Direction::Feature, child),
      };

      let (report, relation) = self.report(direction, child)?;

      let report = LayoutItem::Report(report);

      if let Some((_, items)) = groups.iter_mut().find(|(known, _)| *known == relation) {
        items.push(report);
      } else {
        groups.push((relation, vec![report]));
      }
    }

    let mut children = Vec::new();

    for (relation, mut reports) in groups {
      if let Some((page, usage)) = relation {
        children.push(LayoutItem::Collection(Collection {
          kind: CollectionKind::Physical,
          selector: Some(selector(page, Usages::One(Atom::Id(usage)))),
          no_padding: false,
          children: reports,
        }));
      } else {
        children.append(&mut reports);
      }
    }

    Ok(Collection {
      kind,
      selector: Some(app_selector),
      no_padding: false,
      children,
    })
  }

  fn report<const TOML: bool>(
    &mut self,
    direction: Direction,
    row: &document::Report<TOML>,
  ) -> Result<(Report, Option<Relation>), Error> {
    check_label(row.fields.name.as_deref())?;

    let relation = if let Some(value) = &row.fields.usage_relation {
      let (page, usage) = self.pair(value, Context::Physical)?;

      if page != 0x20 {
        return Err(Error::invalid("expected `Sensors` page for `usageRelation`"));
      }

      Some((page, usage))
    } else {
      None
    };

    let ids = &mut self.ids[direction as usize];

    let id = match row.fields.id {
      Some(id) => usize::from(id.get()),
      None => (1..ids.len()).find(|&id| !ids[id]).ok_or_else(|| Error::invalid("no unused report ids"))?,
    };

    if std::mem::replace(&mut ids[id], true) {
      return Err(Error::invalid(format!("duplicate {} report id {id}", direction.name())));
    }

    let mut children = self.fields(&row.items, direction)?;
    let mut offset = 0;

    if !fix_layout(&mut children, &mut offset, self.packing) {
      return Err(Error::invalid("report requires at least one data field"));
    }

    let tail = (8 - offset % 8) % 8;

    if tail != 0 {
      children.push(FieldItem::Padding(tail.into()));
    }

    combine_padding(&mut children, self.packing);

    Ok((
      Report {
        direction,
        id: Some(id as i128),
        no_padding: false,
        children,
      },
      relation,
    ))
  }

  fn fields<const TOML: bool>(
    &self,
    rows: &[FieldSection<TOML>],
    direction: Direction,
  ) -> Result<Vec<FieldItem>, Error> {
    rows
      .iter()
      .map(|row| match row {
        FieldSection::Logical(row) => {
          self.collection(row, CollectionKind::Logical, direction).map(FieldItem::Collection)
        },
        FieldSection::Physical(row) => {
          self.collection(row, CollectionKind::Physical, direction).map(FieldItem::Collection)
        },
        FieldSection::Variable(Cased(row)) => self.variable(row, direction).map(FieldItem::Field),
        FieldSection::Array(Cased(row)) => self.array(row, direction).map(FieldItem::Field),
        FieldSection::Padding(Cased(row)) => width(row.size_in_bits.get()).map(FieldItem::Padding),
      })
      .collect()
  }

  fn collection<const TOML: bool>(
    &self,
    row: &document::Collection<TOML>,
    kind: CollectionKind,
    direction: Direction,
  ) -> Result<Collection<FieldItem>, Error> {
    let selector = match (&row.fields.usage, &row.fields.usage_transform) {
      (Some(value), None) => self.single(value, kind.into())?,
      (None, Some(value)) => self.transform(value, kind.into())?,
      _ => return Err(Error::invalid("expected exactly one of `usage` and `usageTransform` in the collection")),
    };

    if row.items.is_empty() {
      return Err(Error::invalid("collection requires at least one item"));
    }

    Ok(Collection {
      kind,
      selector: Some(selector),
      no_padding: false,
      children: self.fields(&row.items, direction)?,
    })
  }

  fn packed(&self, bits: i128) -> i128 {
    packed_width(bits, self.packing)
  }

  fn variable(&self, row: &Variable, direction: Direction) -> Result<Field, Error> {
    check_label(row.name.as_deref())?;

    let count = row.count.map(|count| i128::from(count.get()));

    let selector = match (&row.usage, &row.usage_range, &row.usage_transform) {
      (Some(value), None, None) => self.single(value, Context::Variable)?,
      (None, Some(value), None) if count.is_none() => self.range(value, Context::Variable)?.0,
      (None, Some(_), None) => return Err(Error::invalid("cannot set `count` with `usageRange` on a variable item")),
      (None, None, Some(value)) => self.transform(value, Context::Variable)?,
      _ => return Err(Error::invalid("expected exactly one of `usage`, `usageRange`, or `usageTransform`")),
    };

    let (bits, start, end) = logical_width(row, self.permit_width)?;
    let mut properties = vec![Property::Bits(self.packed(bits)), Property::Logical(bounds(start, end))];

    if let Some(count) = count {
      properties.push(Property::Count(count));
    }

    if let Some(Fixed([lo, hi])) = row.physical_value_range {
      properties.push(Property::Physical(bounds(lo.into(), hi.into())));
    }

    match (&row.unit, &row.usage_unit_multiplier) {
      (Some(_), Some(_)) => return Err(Error::invalid("cannot combine `unit` and `usageUnitMultiplier`")),
      (Some(unit), None) => {
        let (wire, exponent) = self.units.resolve(unit)?;
        properties.extend([Property::Unit(wire), Property::UnitExponent(exponent)]);
      },
      (None, Some(Float(multiplier))) => {
        properties.push(Property::UnitExponent(crate::units::multiplier(*multiplier)?));
      },
      (None, None) => {},
    }

    flags(row.report_flags.as_deref(), FieldKind::Variable, direction, &mut properties)?;

    Ok(Field {
      kind: FieldKind::Variable,
      properties,
      selector,
    })
  }

  fn array(&self, row: &Array, direction: Direction) -> Result<Field, Error> {
    check_label(row.name.as_deref())?;
    let (selector, selected) = match (&row.usages, &row.usage_range) {
      (Some(value), None) => self.list(value)?,
      (None, Some(value)) => self.range(value, Context::Array)?,
      _ => return Err(Error::invalid("expected exactly one of `usages` or `usageRange`")),
    };

    let bits = i128::from(u32::BITS - selected.leading_zeros());
    let mut properties = vec![
      Property::Bits(self.packed(bits)),
      Property::Count(row.count.map_or(1, |count| i128::from(count.get()))),
      Property::Logical(bounds(1, selected.into())),
    ];

    flags(row.report_flags.as_deref(), FieldKind::Array, direction, &mut properties)?;

    Ok(Field {
      kind: FieldKind::Array,
      properties,
      selector,
    })
  }

  fn resolve_page(&self, reference: &Atom) -> Result<Page<'_>, Error> {
    self
      .catalog
      .page(reference)
      .ok_or_else(|| Error::invalid(format!("unknown usage page `{}`", display_atom(reference))))
  }

  fn single(&self, value: &UsageReference<2>, context: Context) -> Result<Selector, Error> {
    let (page, usage) = self.pair(value, context)?;
    Ok(selector(page, Usages::One(Atom::Id(usage))))
  }

  fn pair(&self, value: &UsageReference<2>, context: Context) -> Result<(u16, u16), Error> {
    let [page, usage] = atoms(value);
    let page = self.resolve_page(&page)?;

    let usage = resolve_usage(page, &usage, context)?;
    Ok((page.id, usage))
  }

  fn list(&self, entries: &[UsageReference<2>]) -> Result<(Selector, u32), Error> {
    let pairs = entries.iter().map(|v| self.pair(v, Context::Array)).collect::<Result<Vec<_>, _>>()?;

    let Some(&(page, _)) = pairs.first() else {
      return Err(Error::invalid("empty `usages` list"));
    };

    let count = u32::try_from(pairs.len()).map_err(|_| Error::invalid("too many array usages"))?;

    let selection = if pairs.iter().all(|&(other, _)| other == page) {
      selector(page, Usages::List(pairs.into_iter().map(|(_, id)| Atom::Id(id)).collect()))
    } else {
      Selector::Qualified(
        pairs.into_iter().map(|(page, id)| (PageAtom::Checked(Atom::Id(page)), Atom::Id(id))).collect(),
      )
    };

    Ok((selection, count))
  }

  fn range(&self, value: &UsageReference<3>, context: Context) -> Result<(Selector, u32), Error> {
    let [page, lo, hi] = atoms(value);
    let page = self.resolve_page(&page)?;

    let lo = resolve_usage(page, &lo, context)?;
    let hi = resolve_usage(page, &hi, context)?;
    if lo >= hi {
      return Err(Error::invalid("start must be less than end in `usageRange`"));
    }
    // leave interior usage validation to the builder
    Ok((selector(page.id, Usages::Range(bounds(lo, hi))), u32::from(hi) - u32::from(lo) + 1))
  }

  fn transform(&self, value: &UsageReference<3>, context: Context) -> Result<Selector, Error> {
    let [page, usage, modifier] = atoms(value);
    let page = self.resolve_page(&page)?;

    let usage = resolve_usage(page, &usage, context)?;

    let modifier = page
      .usage(&modifier)
      .ok_or_else(|| Error::invalid(format!("unknown usage modifier `{}`", display_atom(&modifier))))?;

    let transformed = usage | modifier.id;

    if let Some(existing) = page.usage(&Atom::Id(transformed)) {
      return Err(Error::invalid(format!("transformed usage conflicts with existing usage `{}`", existing.name)));
    }
    // bypass catalog lookup because only the source usage is registered
    Ok(Selector::OnPage {
      page: PageAtom::Raw(page.id),
      usages: Usages::One(Atom::Id(transformed)),
    })
  }
}

fn atoms<const N: usize>(reference: &UsageReference<N>) -> [Atom; N] {
  match reference {
    UsageReference::Names(Fixed(names)) => std::array::from_fn(|i| Atom::Name(names[i].clone())),
    UsageReference::Ids(Fixed(ids)) => ids.map(|id| Atom::Id(id.get())),
  }
}

fn display_atom(atom: &Atom) -> String {
  match atom {
    Atom::Name(name) => format!("{name:?}"),
    Atom::Id(id) => format!("0x{id:04X}"),
  }
}

fn resolve_usage(page: Page<'_>, reference: &Atom, context: Context) -> Result<u16, Error> {
  let usage = page
    .usage(reference)
    .ok_or_else(|| Error::invalid(format!("unknown usage `{}` on page `{}`", display_atom(reference), page.name)))?;

  if !context.allows(usage.kinds) {
    if context == Context::Array && Context::Variable.allows(usage.kinds) {
      return Err(Error::Unsupported(format!("unsupported array usage `{}`", usage.name)));
    }

    return Err(Error::IncompatibleUsageKind {
      usage: usage.name.into_owned(),
      context,
    });
  }

  Ok(usage.id)
}

fn selector(page: u16, usages: Usages) -> Selector {
  Selector::OnPage {
    page: PageAtom::Checked(Atom::Id(page)),
    usages,
  }
}

fn label<'a>(text: &'a str, key: &str) -> Result<&'a str, Error> {
  if text.is_empty() || text.chars().any(|c| !(c.is_alphanumeric() || c.is_whitespace() || ":-\\/_".contains(c))) {
    return Err(Error::invalid(format!("invalid `{key}` label `{text}`")));
  }

  Ok(text)
}

fn check_label(name: Option<&str>) -> Result<(), Error> {
  // labels affect only C++ output
  if let Some(name) = name {
    label(name, "name")?;
  }

  Ok(())
}

fn bounds<T>(start: T, end: T) -> Bounds<T> {
  Bounds { start, end }
}

fn width(bits: u8) -> Result<i128, Error> {
  if (1..=32).contains(&bits) {
    Ok(i128::from(bits))
  } else {
    Err(Error::expected("sizeInBits", "`1..=32`"))
  }
}

fn numeric_range([lo, hi]: [i32; 2], key: &str) -> Result<(i128, i128), Error> {
  if lo > hi {
    return Err(Error::invalid(format!("minimum exceeds maximum in `{key}`")));
  }

  Ok((i128::from(lo), i128::from(hi)))
}

fn logical_width(row: &Variable, permit_width: bool) -> Result<(i128, i128, i128), Error> {
  let size = row.size_in_bits.map(|bits| width(bits.get())).transpose()?;

  if let Some(LogicalRange::Numeric(Fixed(range))) = &row.logical_value_range {
    let (lo, hi) = numeric_range(*range, "logicalValueRange")?;

    let required = if lo < 0 {
      (2..=32)
        .find(|bits| lo >= -(1 << (bits - 1)) && hi < (1 << (bits - 1)))
        .expect("validated `i32` range")
    } else {
      i128::from(u32::BITS - (hi as u32).leading_zeros()).max(1)
    };

    if size.is_some() && !permit_width {
      return Err(Error::invalid(
        "explicit `sizeInBits` with numeric `logicalValueRange` requires `permitCustomVariableItemSize`",
      ));
    }

    if size.is_some_and(|n| n < required) {
      return Err(Error::invalid(format!("at least {required} bits required for `logicalValueRange`")));
    }

    return Ok((size.unwrap_or(required), lo, hi));
  }

  let signed = if let Some(LogicalRange::Mode(mode)) = &row.logical_value_range {
    if mode.eq_ignore_ascii_case("maxSignedSizeRange") {
      true
    } else if mode.eq_ignore_ascii_case("maxUnsignedSizeRange") {
      false
    } else {
      return Err(Error::invalid(format!("unknown `logicalValueRange` value `{mode}`")));
    }
  } else {
    true
  };

  let bits = size.ok_or_else(|| Error::invalid("missing `sizeInBits` without numeric `logicalValueRange`"))?;

  if signed && bits < 2 {
    return Err(Error::invalid("signed logical range requires at least two bits"));
  }

  if signed {
    Ok((bits, -(1 << (bits - 1)), (1 << (bits - 1)) - 1))
  } else {
    Ok((bits, 0, (1 << bits.min(31)) - 1))
  }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum FlagGroup {
  Data,
  Position,
  Wrap,
  Linearity,
  PreferredState,
  NullState,
  Volatility,
  Encoding,
}

impl FlagGroup {
  fn allowed(self, kind: FieldKind, direction: Direction) -> bool {
    direction != Direction::Input
      || match self {
        Self::Data | Self::Position => true,
        Self::Volatility => false,
        Self::Wrap | Self::Linearity | Self::PreferredState | Self::NullState | Self::Encoding => {
          kind != FieldKind::Array
        },
      }
  }
}

fn flags(
  flags: Option<&[String]>,
  kind: FieldKind,
  direction: Direction,
  out: &mut Vec<Property>,
) -> Result<(), Error> {
  let Some(flags) = flags else {
    return Ok(());
  };

  if flags.is_empty() {
    return Err(Error::invalid("empty `reportFlags` list"));
  }

  let mut seen = HashSet::new();

  for flag in flags {
    let (group, property) = match flag.to_ascii_lowercase().as_str() {
      "data" => (FlagGroup::Data, None),
      "constant" => (FlagGroup::Data, Some(Property::Constant)),
      "absolute" => (FlagGroup::Position, None),
      "relative" => (FlagGroup::Position, Some(Property::Relative)),
      "nowrap" => (FlagGroup::Wrap, None),
      "wrap" => (FlagGroup::Wrap, Some(Property::Wrap)),
      "linear" => (FlagGroup::Linearity, None),
      "nonlinear" => (FlagGroup::Linearity, Some(Property::NonLinear)),
      "preferredstate" => (FlagGroup::PreferredState, None),
      "nopreferredstate" => (FlagGroup::PreferredState, Some(Property::NoPreferred)),
      "nonullposition" => (FlagGroup::NullState, None),
      "nullstate" => (FlagGroup::NullState, Some(Property::NullState)),
      "nonvolatile" => (FlagGroup::Volatility, None),
      "volatile" => (FlagGroup::Volatility, Some(Property::Volatile)),
      "bitfield" => (FlagGroup::Encoding, None),
      "bufferedbytes" => (FlagGroup::Encoding, Some(Property::BufferedBytes)),
      _ => return Err(Error::invalid(format!("unknown report flag `{flag}`"))),
    };

    if !seen.insert(group) {
      return Err(Error::invalid(format!("duplicate or conflicting report flag `{flag}`")));
    }

    if !group.allowed(kind, direction) {
      return Err(Error::invalid(format!("flag `{flag}` is not allowed on this input item")));
    }

    if let Some(property) = property {
      out.push(property);
    }
  }

  Ok(())
}

// allow for up to seven leading pad bits within the four-byte limit in HID 1.11 §8.4
fn fix_layout(items: &mut Vec<FieldItem>, offset: &mut u64, packing: i128) -> bool {
  let mut output = Vec::with_capacity(items.len());
  let mut has_field = false;

  for mut item in std::mem::take(items) {
    let (width, count, is_array, is_padding) = match &mut item {
      FieldItem::Collection(collection) => {
        has_field |= fix_layout(&mut collection.children, offset, packing);
        output.push(item);

        continue;
      },
      FieldItem::Padding(width) => (width, 1, false, true),
      FieldItem::Field(field) => {
        has_field = true;
        let count = field_count(field);
        let width = field
          .properties
          .iter_mut()
          .find_map(|p| match p {
            Property::Bits(v) => Some(v),
            _ => None,
          })
          .expect("lowered field has explicit width");
        (width, count, field.kind == FieldKind::Array, false)
      },
    };

    if is_padding && packing > 0 {
      *offset += packed_width(*width, packing) as u64;
      output.push(item);

      continue;
    }

    let mut bits = *width as u64;

    if !is_array && bits > 25 {
      // start alignment repeats within eight elements
      let (new_bits, pad) = (bits..=32)
        .find_map(|bits| {
          (0..8)
            .find(|pad| (0..count.min(8)).all(|nth| ((*offset + pad + nth * bits) % 8) + bits <= 32))
            .map(|pad| (bits, pad))
        })
        .expect("byte aligned fields can span 32 bits");

      if pad > 0 {
        output.push(FieldItem::Padding(pad.into()));
      }

      *width = new_bits.into();
      bits = new_bits;

      *offset += pad;
    }

    *offset += count * bits;

    output.push(item);
  }

  *items = output;
  has_field
}

fn field_count(field: &Field) -> u64 {
  field
    .properties
    .iter()
    .find_map(|p| match p {
      Property::Count(v) => Some(*v as u64),
      _ => None,
    })
    .unwrap_or_else(|| match &field.selector {
      Selector::OnPage {
        usages: Usages::Range(range),
        ..
      } => u64::from(range.end) - u64::from(range.start) + 1,
      _ => 1,
    })
}

fn packed_width(bits: i128, packing: i128) -> i128 {
  if packing == 0 {
    return bits;
  }

  let width = packing * 8;
  let adjusted = (bits + width - 1) / width * width;

  if adjusted == 24 { 32 } else { adjusted }
}

// match `ReportModule` by merging adjacent padding at its first position within a four-byte span
// keep collection boundaries intact even when merged padding crosses them
fn combine_padding(items: &mut Vec<FieldItem>, packing: i128) {
  fn flatten<'a>(nodes: &'a mut [FieldItem], leaves: &mut Vec<&'a mut FieldItem>) {
    for node in nodes {
      match node {
        FieldItem::Collection(collection) => flatten(&mut collection.children, leaves),
        leaf => leaves.push(leaf),
      }
    }
  }

  let mut leaves = Vec::new();
  flatten(items, &mut leaves);

  let mut previous: Option<(&mut i128, u64)> = None;
  let mut offset = 0_u64;
  for leaf in leaves {
    if let FieldItem::Padding(next) = leaf {
      if let Some((pad, start)) = previous.as_mut() {
        let combined = **pad + *next;

        if combined <= 32 && *start % 8 + combined as u64 <= 32 {
          **pad = combined;
          *next = 0;
          offset = *start + packed_width(combined, packing) as u64;
          continue;
        }
      }

      if let Some((pad, _)) = previous.replace((next, offset)) {
        *pad = packed_width(*pad, packing);
      }

      offset += packed_width(*previous.as_ref().unwrap().0, packing) as u64;
    } else if let FieldItem::Field(field) = leaf {
      if let Some((pad, _)) = previous.take() {
        *pad = packed_width(*pad, packing);
      }

      let bits = field
        .properties
        .iter()
        .find_map(|p| match p {
          Property::Bits(v) => Some(*v as u64),
          _ => None,
        })
        .expect("lowered field has explicit width");

      offset += bits * field_count(field);
    }
  }

  if let Some((pad, _)) = previous.take() {
    *pad = packed_width(*pad, packing);
  }

  fn trim(items: &mut Vec<FieldItem>) {
    items.retain_mut(|item| match item {
      FieldItem::Padding(0) => false,
      FieldItem::Collection(collection) => {
        trim(&mut collection.children);
        true
      },
      _ => true,
    });
  }

  trim(items);
}
