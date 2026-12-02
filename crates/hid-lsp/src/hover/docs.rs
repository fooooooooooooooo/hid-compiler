use hid::catalog::USAGE_KINDS;
use hid::generated::UsageKind;
use hid::model::PropertyKind;

pub fn keyword(owner: &str, spelling: &str) -> Option<&'static str> {
  Some(match (owner, spelling) {
    ("application" | "layout_collection" | "field_collection" | "exact_collection", "application") => {
      "groups reports or nested collections by device function\n\nstructured mode requires a usage of kind `CA`"
    },
    ("layout_collection" | "field_collection" | "exact_collection", "logical") => {
      "groups related controls or reports\n\nstructured mode skips the `Usage` item when no usage is specified"
    },
    ("layout_collection" | "field_collection" | "exact_collection", "physical") => {
      "groups controls that operate together\n\nstructured mode skips the `Usage` item when no usage is specified"
    },
    ("report", "input") => "sends device data to host",
    ("report", "output") => "sends host data to device",
    ("report", "feature") => "lets host read or write device configuration or state",
    ("report_field", "variable") => {
      "assigns each usage one element of `bits` bits in written order\n\nextra elements repeat the last usage if `count` exceeds the number of usages"
    },
    ("report_field", "array") => {
      "holds `count` selector slots of `bits` bits each\n\nby default usages map in written order to logical values `1..=N` and zero means no selection"
    },
    ("usage_page_declaration", "usage_page") => {
      "declares a usage page for this descriptor or extends a page without generated usages when name and ID match"
    },
    ("usage_declaration", "usage") => {
      "adds a named usage for this descriptor with a nonzero `id` and at least one usage kind"
    },
    ("kinds_property", "kinds") => {
      "lists HID usage kinds for a custom usage\n\nusage is valid wherever at least one of its kinds is allowed"
    },
    ("exact_descriptor", "exact") => {
      "emits HID items in written order at specified payload widths\n\nno catalog resolution, width minimization, implicit state changes, or padding"
    },
    ("exact_collection", "collection") => {
      "emits a `Collection` item with one payload byte followed by its children and an `End Collection` item without payload"
    },
    ("raw_page", "raw") => {
      "sets `Usage Page` by numeric ID\n\nselector requires numeric IDs and bypasses catalog and usage kind checks"
    },
    _ => return None,
  })
}

pub const NO_PADDING: &str = "disables implicit byte padding at the end of a report without changing `pad_to`\n\npayload must already contain whole bytes if the final report block or its last field disables padding";

pub fn property(kind: PropertyKind) -> Option<&'static str> {
  Some(match kind {
    PropertyKind::Bits => "sets `Report Size` to a positive number of bits per element or array slot",
    PropertyKind::Count => {
      "sets `Report Count` to a positive number of elements or array slots\n\nrequired for arrays\n\nfor variables defaults to usage count and cannot be smaller"
    },
    PropertyKind::Logical => {
      "sets inclusive bounds for encoded values\n\nnegative minimum makes field signed\n\nexplicit array range needs one value per usage"
    },
    PropertyKind::Physical => {
      "sets inclusive bounds in physical units\n\nboth bounds default to zero and may exceed field bit width"
    },
    PropertyKind::Unit => "sets the raw `Unit` value as an unsigned integer of up to 32 bits\n\ndefaults to zero",
    PropertyKind::UnitExponent => {
      "sets decimal scale in `-8..=7` and defaults to zero\n\nexponent `N` means multiply by `10` to the power `N`"
    },
    PropertyKind::PadTo => {
      "pads declaration to specified total bit size including all elements or array slots\n\nadds constant bits immediately after the field rather than padding to an offset or alignment boundary"
    },
    PropertyKind::NoPadding => NO_PADDING,
    PropertyKind::Relative => {
      "sets the `Relative` flag on a variable or array\n\ndefaults to absolute without this flag"
    },
    PropertyKind::NullState => {
      "sets the `Null State` flag so values outside logical range can indicate no meaningful control state"
    },
    PropertyKind::BufferedBytes => {
      "treats variable payload as an opaque byte stream\n\nfield must start on a byte boundary and contain whole bytes before padding"
    },
    PropertyKind::LegacyRange => {
      "allows logical bounds of captured variable to exceed field bit width\n\nrange ordering and HID item value limits still apply"
    },
    PropertyKind::Constant
    | PropertyKind::Wrap
    | PropertyKind::NonLinear
    | PropertyKind::NoPreferred
    | PropertyKind::Volatile => return None,
  })
}

pub fn exact_tag(tag: &str) -> Option<(&'static str, &'static str)> {
  Some(match tag {
    "usage_page" => ("Usage Page", "global item that selects page for subsequent local usage items"),
    "usage" => ("Usage", "local item that names a control or collection for the next main item"),
    "usage_min" => ("Usage Minimum", "local item that gives first ID in inclusive usage range"),
    "usage_max" => ("Usage Maximum", "local item that gives last ID in inclusive usage range"),
    "logical_min" => ("Logical Minimum", "global item that sets lower bound of encoded values"),
    "logical_max" => ("Logical Maximum", "global item that sets upper bound of encoded values"),
    "physical_min" => ("Physical Minimum", "global item that sets lower bound in physical units"),
    "physical_max" => ("Physical Maximum", "global item that sets upper bound in physical units"),
    "report_id" => ("Report ID", "global item that selects numbered report"),
    "report_size" => ("Report Size", "global item that sets bits per element"),
    "report_count" => ("Report Count", "global item that sets number of elements"),
    "input" => ("Input", "main item for data sent from device to host with raw flags in the payload"),
    "output" => ("Output", "main item for data sent from host to device with raw flags in the payload"),
    "feature" => (
      "Feature",
      "main item for configuration or state that the host can read or write with raw flags in the payload",
    ),
    "unit" => ("Unit", "global item that sets raw HID unit encoding"),
    "unit_exponent" => ("Unit Exponent", "global item that sets raw HID decimal scale encoding"),
    _ => return None,
  })
}

pub fn kind_code(spelling: &str) -> Option<(&'static str, UsageKind)> {
  USAGE_KINDS.iter().find(|(code, _)| code.eq_ignore_ascii_case(spelling)).copied()
}

pub fn kind_name(kind: UsageKind) -> &'static str {
  match kind {
    UsageKind::Lc => "Linear Control",
    UsageKind::Ooc => "On/Off Control",
    UsageKind::Mc => "Momentary Control",
    UsageKind::Osc => "One Shot Control",
    UsageKind::Rtc => "Retrigger Control",
    UsageKind::Sel => "Selector",
    UsageKind::Sv => "Static Value",
    UsageKind::Sf => "Static Flag",
    UsageKind::Dv => "Dynamic Value",
    UsageKind::Df => "Dynamic Flag",
    UsageKind::BufferedBytes => "Buffered Bytes",
    UsageKind::Nary => "Named Array",
    UsageKind::Ca => "Application Collection",
    UsageKind::Cl => "Logical Collection",
    UsageKind::Cp => "Physical Collection",
    UsageKind::Us => "Usage Switch",
    UsageKind::Um => "Usage Modifier",
  }
}
