use std::collections::BTreeMap;

use super::{Width, Writer, tag_prefix};
use crate::catalog::{Catalog, Page};
use crate::model::{
  Atom, Bounds, Collection, Direction, ExactTag, Field, FieldItem, FieldKind, LayoutItem, PageAtom, Property, Report,
  Selector, Structured, Usages,
};
use crate::numbers::{ElementCount, FieldWidth, PayloadBits, ReportId, ReportKey};

pub(crate) fn encode(input: &Structured, catalog: &Catalog, writer: Writer) -> Writer {
  let mut reports = BTreeMap::new();

  for app in &input.applications {
    count_fragments(app, &mut reports);
  }

  let mut encoder = Encoder {
    writer,
    globals: Globals::new(input.optimize),
    catalog,
    reports,
  };

  for app in &input.applications {
    encoder.layout(app);
  }

  encoder.writer
}

#[derive(Default)]
struct Payload {
  remaining_fragments: usize,
  bits: PayloadBits,
}

fn report_key(report: &Report) -> ReportKey {
  (report.direction, report.id.map(|id| ReportId::from_raw(id).expect("validated numbered report ID")))
}

fn count_fragments(collection: &Collection<LayoutItem>, reports: &mut BTreeMap<ReportKey, Payload>) {
  for child in &collection.children {
    match child {
      LayoutItem::Collection(collection) => count_fragments(collection, reports),
      LayoutItem::Report(report) => {
        reports.entry(report_key(report)).or_default().remaining_fragments += 1;
      },
      LayoutItem::UnresolvedReport { .. } => unreachable!("validated report header"),
    }
  }
}

struct Encoder<'a> {
  writer: Writer,
  globals: Globals,
  catalog: &'a Catalog,
  reports: BTreeMap<ReportKey, Payload>,
}

impl Encoder<'_> {
  fn layout(&mut self, collection: &Collection<LayoutItem>) {
    self.open(collection);

    for child in &collection.children {
      match child {
        LayoutItem::Collection(collection) => self.layout(collection),
        LayoutItem::Report(report) => self.report(report),
        LayoutItem::UnresolvedReport { .. } => unreachable!("validated report header"),
      }
    }

    self.writer.close();
  }

  fn open<T>(&mut self, collection: &Collection<T>) {
    if let Some(selector) = &collection.selector {
      let selector = self.resolve(selector);
      self.usages(&selector);
    }

    self.writer.open(collection.kind);
  }

  fn report(&mut self, report: &Report) {
    let key @ (direction, id) = report_key(report);

    if let Some(id) = id {
      self.global(ExactTag::ReportId, Packed::unsigned(u32::from(id.get())));
    }

    // report IDs are global but payload offsets are per direction and ID
    let mut bits = self.reports[&key].bits;
    self.fields(&report.children, direction, &mut bits);
    let payload = self.reports.get_mut(&key).expect("counted report fragment");
    payload.bits = bits;
    payload.remaining_fragments -= 1;

    if payload.remaining_fragments == 0 {
      // keep tail padding outside nested field collections
      // validation guarantees zero tail padding when the final field or scope disables it
      self.pad(direction, bits.byte_padding());
    }
  }

  fn fields(&mut self, items: &[FieldItem], direction: Direction, bits: &mut PayloadBits) {
    let mut pending: Option<Data> = None;

    for item in items {
      if let FieldItem::Field(field) = item {
        let data = Data::new(field, self.resolve(&field.selector));
        *bits = bits.checked_add(data.footprint()).expect("validated report payload");

        if self.globals.optimize
          && let Some(previous) = pending.as_mut()
          && previous.try_merge(&data)
        {
          continue;
        }

        if let Some(previous) = pending.replace(data) {
          self.data(direction, &previous);
        }
        continue;
      }

      if let Some(previous) = pending.take() {
        self.data(direction, &previous);
      }

      match item {
        FieldItem::Collection(collection) => {
          self.open(collection);
          self.fields(&collection.children, direction, bits);
          self.writer.close();
        },
        FieldItem::Padding(padding) => {
          let padding = PayloadBits::explicit_padding(*padding).expect("validated explicit padding");
          self.pad(direction, padding);
          *bits = bits.checked_add(padding).expect("validated report payload");
        },
        FieldItem::Field(_) => unreachable!(),
      }
    }

    if let Some(previous) = pending {
      self.data(direction, &previous);
    }
  }

  fn resolve_page(&self, page: &PageAtom) -> (u16, Option<Page<'_>>) {
    match page {
      PageAtom::Checked(atom) => {
        let page = self.catalog.page(atom).expect("validated usage page");
        (page.id, Some(page))
      },
      PageAtom::Raw(page) => (*page, None),
    }
  }

  fn resolve(&self, selector: &Selector) -> ResolvedUsages {
    let (page, usages) = match selector {
      Selector::Unresolved => unreachable!("validated selector"),
      Selector::OnPage { page, usages } => (page, usages),
      Selector::Qualified(usages) => {
        return ResolvedUsages {
          page: 0,
          local: LocalUsages::Qualified(
            usages
              .iter()
              .map(|(page, usage)| {
                let (page, catalog_page) = self.resolve_page(page);
                (u32::from(page) << 16) | u32::from(usage_id(catalog_page, usage))
              })
              .collect(),
          ),
        };
      },
    };

    let (page, catalog_page) = self.resolve_page(page);
    let id = |usage: &Atom| usage_id(catalog_page, usage);
    let local = match usages {
      Usages::One(usage) => LocalUsages::List(vec![id(usage)]),
      Usages::List(usages) => LocalUsages::List(usages.iter().map(id).collect()),
      Usages::Range(range) => LocalUsages::Range(range.start, range.end),
    };

    ResolvedUsages { page, local }
  }

  fn usages(&mut self, usages: &ResolvedUsages) {
    use ExactTag::*;

    if !matches!(&usages.local, LocalUsages::Qualified(_)) {
      self.global(UsagePage, Packed::unsigned(u32::from(usages.page)));
    }

    match &usages.local {
      LocalUsages::Qualified(ids) => {
        for &value in ids {
          self.write(Usage, Packed {
            width: Width::Dword,
            value,
          });
        }
      },
      LocalUsages::List(ids) => {
        for &id in ids {
          self.write(Usage, Packed::unsigned(u32::from(id)));
        }
      },
      LocalUsages::Range(start, end) => {
        self.write(UsageMin, Packed::unsigned(u32::from(*start)));
        self.write(UsageMax, Packed::unsigned(u32::from(*end)));
      },
    }
  }

  fn data(&mut self, direction: Direction, field: &Data) {
    use ExactTag::*;

    self.usages(&field.usages);

    let properties = field.properties;
    let physical_min = Packed::signed(properties.physical.0);
    let physical_max = self.maximum(properties.physical);
    let unit = Packed::unsigned(properties.unit);
    // encode `Unit Exponent` as signed four bits without sign extension to `i8`
    let exponent = Packed::unsigned(u32::from(properties.exponent as u8 & 0x0F));
    for (tag, value) in [
      (PhysicalMin, physical_min),
      (PhysicalMax, physical_max),
      (Unit, unit),
      (UnitExponent, exponent),
    ] {
      // match unoptimized Waratah arrays without inheriting stale globals from previous fields
      if properties.kind == FieldKind::Variable || value != Packed::ZERO || self.globals.changed(tag, value) {
        self.global(tag, value);
      }
    }
    self.logical(properties.logical);
    self.main(direction, field.width, field.count, properties.flags);

    self.pad(direction, field.footprint().checked_sub(field.used()).expect("validated field footprint"));
  }

  fn pad(&mut self, direction: Direction, bits: PayloadBits) {
    if bits == PayloadBits::ZERO {
      return;
    }

    self.logical((0, 0));

    // use `u32` report sizes and counts and at most three `Main` items for any `u64` span
    let max_width = u64::from(FieldWidth::MAX.get());
    let max_count = u64::from(ElementCount::MAX.get());
    let mut full = bits.get() / max_width;
    while full > 0 {
      let count = ElementCount::from_raw(i128::from(full.min(max_count))).expect("bounded positive padding count");
      self.main(direction, FieldWidth::MAX, count, CONSTANT_VARIABLE);
      full -= u64::from(count.get());
    }

    if let Some(remaining) = FieldWidth::from_raw(i128::from(bits.get() % max_width)) {
      self.main(direction, remaining, ElementCount::ONE, CONSTANT_VARIABLE);
    }
  }

  fn logical(&mut self, bounds: (i128, i128)) {
    self.global(ExactTag::LogicalMin, Packed::signed(bounds.0));
    self.global(ExactTag::LogicalMax, self.maximum(bounds));
  }

  fn maximum(&self, (min, max): (i128, i128)) -> Packed {
    if min < 0 {
      Packed::signed(max)
    } else {
      Packed::unsigned(u32::try_from(max).expect("validated unsigned maximum"))
    }
  }

  fn main(&mut self, direction: Direction, width: FieldWidth, count: ElementCount, flags: u32) {
    self.global(ExactTag::ReportCount, Packed::unsigned(count.get()));
    self.global(ExactTag::ReportSize, Packed::unsigned(width.get()));

    let tag = match direction {
      Direction::Input => ExactTag::Input,
      Direction::Output => ExactTag::Output,
      Direction::Feature => ExactTag::Feature,
    };
    self.write(tag, Packed::unsigned(flags));
  }

  fn global(&mut self, tag: ExactTag, value: Packed) {
    if !self.globals.optimize || self.globals.changed(tag, value) {
      self.write(tag, value);
      self.globals.set(tag, value);
    }
  }

  fn write(&mut self, tag: ExactTag, value: Packed) {
    self.writer.item(tag_prefix(tag), value.width, value.value);
  }
}

const VARIABLE: u32 = 1 << 1;
const CONSTANT_VARIABLE: u32 = 1 | VARIABLE;
const BUFFERED_BYTES: u32 = 1 << 8;

fn usage_id(page: Option<Page<'_>>, usage: &Atom) -> u16 {
  match usage {
    Atom::Id(id) => *id,
    name => page.and_then(|page| page.usage(name)).expect("validated usage name").id,
  }
}

struct ResolvedUsages {
  page: u16,
  local: LocalUsages,
}

enum LocalUsages {
  List(Vec<u16>),
  Qualified(Vec<u32>),
  Range(u16, u16),
}

impl LocalUsages {
  fn count(&self) -> ElementCount {
    match self {
      Self::List(ids) => ElementCount::from_len(ids.len()),
      Self::Qualified(ids) => ElementCount::from_len(ids.len()),
      Self::Range(start, end) => ElementCount::from_range(*start, *end),
    }
    .expect("validated usage count")
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Properties {
  kind: FieldKind,
  flags: u32,
  logical: (i128, i128),
  physical: (i128, i128),
  unit: u32,
  exponent: i8,
}

struct Data {
  usages: ResolvedUsages,
  properties: Properties,
  width: FieldWidth,
  count: ElementCount,
  pad_to: Option<PayloadBits>,
}

impl Data {
  fn new(field: &Field, usages: ResolvedUsages) -> Self {
    let kind = field.kind;
    let selected = usages.local.count();
    let mut properties = Properties {
      kind,
      flags: if kind == FieldKind::Variable { VARIABLE } else { 0 },
      logical: (1, i128::from(selected.get())),
      physical: (0, 0),
      unit: 0,
      exponent: 0,
    };

    let mut width = None;
    let mut count = selected;
    let mut pad_to = None;

    for property in &field.properties {
      match property {
        Property::Unresolved(_) => unreachable!("validated property"),
        Property::Bits(value) => width = Some(FieldWidth::from_raw(*value).expect("validated field width")),
        Property::Count(value) => count = ElementCount::from_raw(*value).expect("validated element count"),
        Property::Unit(value) => properties.unit = u32::try_from(*value).expect("validated unit"),
        Property::UnitExponent(value) => properties.exponent = i8::try_from(*value).expect("validated unit exponent"),
        Property::Logical(value) => properties.logical = bound_values(value),
        Property::Physical(value) => properties.physical = bound_values(value),
        Property::PadTo(value) => pad_to = Some(PayloadBits::from_raw(*value).expect("validated padding target")),
        Property::Constant => properties.flags |= 1,
        Property::Relative => properties.flags |= 1 << 2,
        Property::Wrap => properties.flags |= 1 << 3,
        Property::NonLinear => properties.flags |= 1 << 4,
        Property::NoPreferred => properties.flags |= 1 << 5,
        Property::NullState => properties.flags |= 1 << 6,
        Property::Volatile => properties.flags |= 1 << 7,
        Property::BufferedBytes => properties.flags |= BUFFERED_BYTES,
        Property::NoPadding | Property::LegacyRange => {},
      }
    }

    Self {
      usages,
      properties,
      width: width.expect("validated field has a width"),
      count,
      pad_to,
    }
  }

  fn try_merge(&mut self, next: &Self) -> bool {
    // combining fields with repeated usages would change which elements inherit the last usage
    if self.properties.kind != FieldKind::Variable
      || self.properties.flags & BUFFERED_BYTES != 0
      || self.properties != next.properties
      || self.width != next.width
      || self.usages.page != next.usages.page
      || self.pad_to.is_some()
      || next.pad_to.is_some()
      || self.count != self.usages.local.count()
      || next.count != next.usages.local.count()
    {
      return false;
    }

    let (LocalUsages::List(current), LocalUsages::List(next_usages)) = (&mut self.usages.local, &next.usages.local)
    else {
      return false;
    };
    let Some(count) = self.count.checked_add(next.count) else {
      return false;
    };
    self.count = count;
    current.extend_from_slice(next_usages);
    true
  }

  fn used(&self) -> PayloadBits {
    PayloadBits::field(self.width, self.count)
  }

  fn footprint(&self) -> PayloadBits {
    self.pad_to.unwrap_or_else(|| self.used())
  }
}

fn bound_values(bounds: &Bounds<i128>) -> (i128, i128) {
  (bounds.start, bounds.end)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Packed {
  width: Width,
  value: u32,
}

impl Packed {
  const ZERO: Self = Self {
    width: Width::Byte,
    value: 0,
  };

  fn unsigned(value: u32) -> Self {
    let width = if u8::try_from(value).is_ok() {
      Width::Byte
    } else if u16::try_from(value).is_ok() {
      Width::Word
    } else {
      Width::Dword
    };

    Self { width, value }
  }

  fn signed(value: i128) -> Self {
    let value = i32::try_from(value).expect("validated signed bound");
    let width = if i8::try_from(value).is_ok() {
      Width::Byte
    } else if i16::try_from(value).is_ok() {
      Width::Word
    } else {
      Width::Dword
    };

    Self {
      width,
      value: value as u32,
    }
  }
}

struct Globals {
  optimize: bool,
  // `Global` item tags occupy `0..=9` in the tag nibble
  state: [Option<Packed>; 10],
}

impl Globals {
  fn new(optimize: bool) -> Self {
    let mut globals = Self {
      optimize,
      state: [None; 10],
    };

    for tag in [
      ExactTag::PhysicalMin,
      ExactTag::PhysicalMax,
      ExactTag::Unit,
      ExactTag::UnitExponent,
    ] {
      globals.set(tag, Packed::ZERO);
    }

    globals
  }

  fn changed(&self, tag: ExactTag, value: Packed) -> bool {
    self.state[usize::from(tag_prefix(tag) >> 4)] != Some(value)
  }

  fn set(&mut self, tag: ExactTag, value: Packed) {
    self.state[usize::from(tag_prefix(tag) >> 4)] = Some(value);
  }
}
