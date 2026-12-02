use crate::catalog::Catalog;
use crate::model::{CollectionKind, Draft, Exact, ExactTag, ExactWidth};
use crate::{BuildError, Location, ValidationError, ValidationFailure};

mod structured;

// strict validation runs first but only encoding can enforce the USB length limit
pub(crate) fn encode(input: &Draft, catalog: &Catalog) -> Result<Vec<u8>, BuildError> {
  let mut writer = Writer::default();

  match input {
    Draft::Exact(items) => exact(items, &mut writer),
    Draft::Structured(input) => writer = structured::encode(input, catalog, writer),
  }

  writer.finish()
}

// two bytes for `wDescriptorLength` in USB HID class descriptor
const MAX_DESCRIPTOR_SIZE: usize = u16::MAX as usize;

#[derive(Default)]
struct Writer {
  bytes: Vec<u8>,
  overflow: bool,
}

impl Writer {
  fn item(&mut self, tag: u8, width: Width, value: u32) {
    let (code, length) = match width {
      Width::Empty => (0, 0),
      Width::Byte => (1, 1),
      Width::Word => (2, 2),
      Width::Dword => (3, 4),
    };

    if self.overflow || self.bytes.len() + 1 + length > MAX_DESCRIPTOR_SIZE {
      self.overflow = true;
      return;
    }

    self.bytes.push(tag | code);
    self.bytes.extend_from_slice(&value.to_le_bytes()[..length]);
  }

  fn finish(self) -> Result<Vec<u8>, BuildError> {
    if self.overflow {
      return Err(BuildError {
        failures: vec![ValidationFailure::new(
          ValidationError::DescriptorSizeOverflow {
            limit: MAX_DESCRIPTOR_SIZE,
          },
          Location::default(),
        )],
      });
    }

    Ok(self.bytes)
  }

  fn open(&mut self, kind: CollectionKind) {
    let value = match kind {
      CollectionKind::Physical => 0,
      CollectionKind::Application => 1,
      CollectionKind::Logical => 2,
    };

    self.item(0xA0, Width::Byte, value);
  }

  fn close(&mut self) {
    self.item(0xC0, Width::Empty, 0);
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
  Empty,
  Byte,
  Word,
  Dword,
}

fn exact(items: &[Exact], writer: &mut Writer) {
  for item in items {
    match item {
      Exact::Item { tag, width, value } => writer.item(
        tag_prefix(*tag),
        match width {
          ExactWidth::U8 => Width::Byte,
          ExactWidth::U16 => Width::Word,
          ExactWidth::U32 => Width::Dword,
        },
        *value as u32,
      ),
      Exact::Collection { kind, children } => {
        writer.open(*kind);
        exact(children, writer);
        writer.close();
      },
    }
  }
}

const fn tag_prefix(tag: ExactTag) -> u8 {
  match tag {
    ExactTag::UsagePage => 0x04,
    ExactTag::LogicalMin => 0x14,
    ExactTag::LogicalMax => 0x24,
    ExactTag::PhysicalMin => 0x34,
    ExactTag::PhysicalMax => 0x44,
    ExactTag::UnitExponent => 0x54,
    ExactTag::Unit => 0x64,
    ExactTag::ReportSize => 0x74,
    ExactTag::ReportId => 0x84,
    ExactTag::ReportCount => 0x94,
    ExactTag::Usage => 0x08,
    ExactTag::UsageMin => 0x18,
    ExactTag::UsageMax => 0x28,
    ExactTag::Input => 0x80,
    ExactTag::Output => 0x90,
    ExactTag::Feature => 0xB0,
  }
}

#[cfg(test)]
mod tests {
  use crate::model::*;

  fn item(tag: ExactTag, width: ExactWidth, value: i128) -> Exact {
    Exact::Item { tag, width, value }
  }

  #[test]
  fn exact_preserves_literal_width_order_and_collections() {
    use ExactTag::*;
    use ExactWidth::*;

    let exact = DescriptorBuilder::exact(vec![
      item(UsagePage, U16, 0xFF00),
      item(Usage, U32, 0xFFFF1234),
      Exact::Collection {
        kind: CollectionKind::Application,
        children: vec![
          item(ReportId, U8, 0x11),
          item(LogicalMin, U8, 0x81),
          item(LogicalMax, U16, 0x007F),
          Exact::Collection {
            kind: CollectionKind::Physical,
            children: vec![item(ReportCount, U16, 1), item(ReportSize, U8, 8), item(Output, U32, 2)],
          },
          item(Feature, U8, 0),
        ],
      },
    ]);

    #[rustfmt::skip]
    let expected = [
      0x06, 0x00, 0xFF,                // UsagePage(65280)
      0x0B, 0x34, 0x12, 0xFF, 0xFF,    // UsagePage(65535) - UsageId(4660)
      0xA1, 0x01,                      // Collection(Application)
      0x85, 0x11,                      //     ReportId(17)
      0x15, 0x81,                      //     LogicalMinimum(-127)
      0x26, 0x7F, 0x00,                //     LogicalMaximum(127)
      0xA1, 0x00,                      //     Collection(Physical)
      0x96, 0x01, 0x00,                //         ReportCount(1)
      0x75, 0x08,                      //         ReportSize(8)
      0x93, 0x02, 0x00, 0x00, 0x00,    //         Output(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, NonVolatile, BitField)
      0xC0,                            //     EndCollection()
      0xB1, 0x00,                      //     Feature(Data, Array, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, NonVolatile, BitField)
      0xC0,                            // EndCollection()
    ];

    assert_eq!(exact.build().unwrap().as_bytes(), expected);
  }

  #[test]
  fn report_descriptor_length_is_bounded_by_the_usb_u16() {
    let items = || (0..13_107).map(|_| item(ExactTag::Usage, ExactWidth::U32, 0)).collect::<Vec<_>>();
    assert_eq!(DescriptorBuilder::exact(items()).build().unwrap().as_bytes().len(), 65_535);

    let mut overflow = items();
    overflow.push(item(ExactTag::Usage, ExactWidth::U8, 0));
    let Err(error) = DescriptorBuilder::exact(overflow).build() else {
      panic!("accepted oversized descriptor")
    };

    assert!(matches!(error.failures[0].error, crate::ValidationError::DescriptorSizeOverflow { .. }));
  }

  fn selector(page: u16, usages: Usages) -> Selector {
    Selector::OnPage {
      page: PageAtom::Checked(Atom::Id(page)),
      usages,
    }
  }

  fn usage(id: u16) -> Usages {
    Usages::One(Atom::Id(id))
  }

  fn collection<T>(kind: CollectionKind, selector: Option<Selector>, children: Vec<T>) -> Collection<T> {
    Collection {
      kind,
      selector,
      no_padding: false,
      children,
    }
  }

  fn report(direction: Direction, id: Option<i128>, children: Vec<FieldItem>) -> LayoutItem {
    LayoutItem::Report(Report {
      direction,
      id,
      no_padding: false,
      children,
    })
  }

  fn bounds<T>(start: T, end: T) -> Bounds<T> {
    Bounds { start, end }
  }

  fn variable(selector: Selector, bits: i128, (min, max): (i128, i128), extra: Vec<Property>) -> FieldItem {
    FieldItem::Field(Field {
      kind: FieldKind::Variable,
      properties: [Property::Bits(bits), Property::Logical(bounds(min, max))].into_iter().chain(extra).collect(),
      selector,
    })
  }

  fn descriptor(children: Vec<LayoutItem>) -> Structured {
    Structured {
      optimize: true,
      no_padding: false,
      pages: vec![],
      applications: vec![collection(
        CollectionKind::Application,
        Some(selector(1, usage(2))),
        children,
      )],
    }
  }

  #[test]
  fn optimized_mouse_resets_bounds_before_tail_padding() {
    let pointer = FieldItem::Collection(collection(CollectionKind::Physical, Some(selector(1, usage(1))), vec![
      variable(selector(1, usage(0x30)), 8, (-128, 127), vec![Property::Relative]),
      variable(selector(1, usage(0x31)), 8, (-128, 127), vec![Property::Relative]),
      variable(selector(9, Usages::Range(bounds(1, 3))), 1, (0, 1), vec![]),
    ]));
    let input = report(Direction::Input, Some(1), vec![pointer]);
    let model = DescriptorBuilder::structured(descriptor(vec![input]));

    #[rustfmt::skip]
    let expected = [
      0x05, 0x01, // UsagePage(Generic Desktop[1])
      0x09, 0x02, // UsageId(Mouse[2])
      0xA1, 0x01, // Collection(Application)
      0x85, 0x01, //     ReportId(1)
      0x09, 0x01, //     UsageId(Pointer[1])
      0xA1, 0x00, //     Collection(Physical)
      0x09, 0x30, //         UsageId(X[48])
      0x09, 0x31, //         UsageId(Y[49])
      0x15, 0x80, //         LogicalMinimum(-128)
      0x25, 0x7F, //         LogicalMaximum(127)
      0x95, 0x02, //         ReportCount(2)
      0x75, 0x08, //         ReportSize(8)
      0x81, 0x06, //         Input(Data, Variable, Relative, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0x05, 0x09, //         UsagePage(Button[9])
      0x19, 0x01, //         UsageIdMin(Button 1[1])
      0x29, 0x03, //         UsageIdMax(Button 3[3])
      0x15, 0x00, //         LogicalMinimum(0)
      0x25, 0x01, //         LogicalMaximum(1)
      0x95, 0x03, //         ReportCount(3)
      0x75, 0x01, //         ReportSize(1)
      0x81, 0x02, //         Input(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0xC0,       //     EndCollection()
      0x25, 0x00, //     LogicalMaximum(0)
      0x95, 0x01, //     ReportCount(1)
      0x75, 0x05, //     ReportSize(5)
      0x81, 0x03, //     Input(Constant, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0xC0,       // EndCollection()
    ];

    assert_eq!(model.build().unwrap().as_bytes(), expected);
  }

  #[test]
  fn structured_signed_maxima_change_encoding_when_minima_cross_zero() {
    let report = report(Direction::Output, None, vec![
      variable(selector(1, usage(0x30)), 16, (-1, 255), vec![
        Property::Physical(bounds(-128, 255)),
        Property::Unit(0x1234),
        Property::UnitExponent(-2),
        Property::Wrap,
        Property::NonLinear,
        Property::NoPreferred,
        Property::Volatile,
      ]),
      variable(selector(1, usage(0x31)), 8, (0, 255), vec![Property::Physical(bounds(0, 255))]),
    ]);

    let model = DescriptorBuilder::structured(descriptor(vec![report]));

    #[rustfmt::skip]
    let expected = [
      0x05, 0x01,          // UsagePage(Generic Desktop[1])
      0x09, 0x02,          // UsageId(Mouse[2])
      0xA1, 0x01,          // Collection(Application)
      0x09, 0x30,          //     UsageId(X[48])
      0x35, 0x80,          //     PhysicalMinimum(-128)
      0x46, 0xFF, 0x00,    //     PhysicalMaximum(255)
      0x66, 0x34, 0x12,    //     Unit(0x1234)
      0x55, 0x0E,          //     UnitExponent(0.01)
      0x15, 0xFF,          //     LogicalMinimum(-1)
      0x26, 0xFF, 0x00,    //     LogicalMaximum(255)
      0x95, 0x01,          //     ReportCount(1)
      0x75, 0x10,          //     ReportSize(16)
      0x91, 0xBA,          //     Output(Data, Variable, Absolute, Wrap, NonLinear, NoPreferredState, NoNullPosition, Volatile, BitField)
      0x09, 0x31,          //     UsageId(Y[49])
      0x35, 0x00,          //     PhysicalMinimum(0)
      0x45, 0xFF,          //     PhysicalMaximum(255)
      0x65, 0x00,          //     Unit(None)
      0x55, 0x00,          //     UnitExponent(1)
      0x15, 0x00,          //     LogicalMinimum(0)
      0x25, 0xFF,          //     LogicalMaximum(255)
      0x75, 0x08,          //     ReportSize(8)
      0x91, 0x02,          //     Output(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, NonVolatile, BitField)
      0xC0,                // EndCollection()
    ];

    assert_eq!(model.build().unwrap().as_bytes(), expected);
  }

  #[test]
  fn padding_is_applied_only_at_the_last_fragment_of_each_direction_and_id() {
    let first = report(Direction::Input, Some(7), vec![variable(selector(9, usage(1)), 1, (0, 1), vec![])]);
    let output = report(Direction::Output, Some(7), vec![variable(selector(9, usage(2)), 2, (0, 1), vec![])]);
    let other = report(Direction::Input, Some(8), vec![variable(selector(9, usage(3)), 8, (0, 1), vec![])]);
    let last = report(Direction::Input, Some(7), vec![variable(selector(9, usage(4)), 7, (0, 1), vec![])]);

    let model = DescriptorBuilder::structured(descriptor(vec![first, output, other, last]));

    #[rustfmt::skip]
    let expected = [
      0x05, 0x01, // UsagePage(Generic Desktop[1])
      0x09, 0x02, // UsageId(Mouse[2])
      0xA1, 0x01, // Collection(Application)
      0x85, 0x07, //     ReportId(7)
      0x05, 0x09, //     UsagePage(Button[9])
      0x09, 0x01, //     UsageId(Button 1[1])
      0x15, 0x00, //     LogicalMinimum(0)
      0x25, 0x01, //     LogicalMaximum(1)
      0x95, 0x01, //     ReportCount(1)
      0x75, 0x01, //     ReportSize(1)
      0x81, 0x02, //     Input(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0x09, 0x02, //     UsageId(Button 2[2])
      0x75, 0x02, //     ReportSize(2)
      0x91, 0x02, //     Output(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, NonVolatile, BitField)
      0x25, 0x00, //     LogicalMaximum(0)
      0x75, 0x06, //     ReportSize(6)
      0x91, 0x03, //     Output(Constant, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, NonVolatile, BitField)
      0x85, 0x08, //     ReportId(8)
      0x09, 0x03, //     UsageId(Button 3[3])
      0x25, 0x01, //     LogicalMaximum(1)
      0x75, 0x08, //     ReportSize(8)
      0x81, 0x02, //     Input(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0x85, 0x07, //     ReportId(7)
      0x09, 0x04, //     UsageId(Button 4[4])
      0x75, 0x07, //     ReportSize(7)
      0x81, 0x02, //     Input(Data, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0xC0,       // EndCollection()
    ];

    assert_eq!(model.build().unwrap().as_bytes(), expected);
  }

  #[test]
  fn u64_padding_uses_a_bounded_number_of_main_items() {
    let input = report(Direction::Input, None, vec![FieldItem::Padding(i128::from(u64::MAX - 7))]);
    let model = DescriptorBuilder::structured(descriptor(vec![input]));

    #[rustfmt::skip]
    let expected = [
      0x05, 0x01,                      // UsagePage(Generic Desktop[1])
      0x09, 0x02,                      // UsageId(Mouse[2])
      0xA1, 0x01,                      // Collection(Application)
      0x15, 0x00,                      //     LogicalMinimum(0)
      0x25, 0x00,                      //     LogicalMaximum(0)
      0x97, 0xFF, 0xFF, 0xFF, 0xFF,    //     ReportCount(4294967295)
      0x77, 0xFF, 0xFF, 0xFF, 0xFF,    //     ReportSize(4294967295)
      0x81, 0x03,                      //     Input(Constant, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0x95, 0x01,                      //     ReportCount(1)
      0x81, 0x03,                      //     Input(Constant, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0x77, 0xF8, 0xFF, 0xFF, 0xFF,    //     ReportSize(4294967288)
      0x81, 0x03,                      //     Input(Constant, Variable, Absolute, NoWrap, Linear, PreferredState, NoNullPosition, BitField)
      0xC0,                            // EndCollection()
    ];

    assert_eq!(model.build().unwrap().as_bytes(), expected);
  }
}
