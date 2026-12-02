use hid::Atom;
use hid::catalog::{Context, USAGE_KINDS};
use hid::generated::{HUT_VERSION, UsageKind};
use hid::model::PropertyKind;
use hid_dsl::{Analysis, Span, parse_atom, parse_unsigned};
use tree_sitter::Node;

use crate::hut::Descriptions;

mod docs;

pub fn describe(
  text: &str,
  root: Node<'_>,
  analysis: &Analysis,
  descriptions: &Descriptions,
  at: usize,
) -> Option<(Span, String)> {
  let leaf = root.descendant_for_byte_range(at, at.checked_add(1)?)?;

  if leaf.child_count() != 0 || leaf.is_missing() || leaf.is_error() || leaf.is_extra() {
    return None;
  }

  let parent = leaf.parent()?;

  let syntax = Dsl {
    text,
    analysis,
    descriptions,
  };

  let (node, description) = syntax.describe_token(leaf, parent)?;
  Some((node.byte_range(), description))
}

struct Dsl<'a> {
  text: &'a str,
  analysis: &'a Analysis,
  descriptions: &'a Descriptions,
}

impl Dsl<'_> {
  fn describe_token<'tree>(&self, leaf: Node<'tree>, parent: Node<'tree>) -> Option<(Node<'tree>, String)> {
    let spelling = self.text(leaf)?;

    let (node, description) = match (leaf.kind(), parent.kind()) {
      ("integer_literal" | "-", "negative_integer") => (parent, self.number(parent)?),
      ("identifier" | "integer_literal" | "string_literal" | "raw_string_literal", _) => {
        (leaf, self.atom(leaf, parent)?)
      },
      ("..=", "usage_range") => (parent, self.usage_range(parent)?),
      ("..=", "signed_range") => (parent, self.bounds(parent)?),
      ("[" | "]", "usage_list" | "raw_usage_list") => {
        let mut cursor = parent.walk();
        let count = parent.named_children(&mut cursor).filter(|child| !child.is_extra() && !child.is_missing()).count();

        (leaf, format!("**usage list** · {count} selected\n\nselects usages in written order"))
      },
      (_, "item_tag") => {
        let (title, hint) = docs::exact_tag(spelling)?;
        (leaf, format!("**{title}**\n\n{hint}"))
      },
      (_, "item_width") => {
        let bits = width(spelling)?;
        let bytes = bits / 8;
        let unit = if bytes == 1 { "byte" } else { "bytes" };

        (
          leaf,
          format!(
            "**`{spelling}`** · {bytes} payload {unit}\n\nsets encoded HID item width rather than report field width"
          ),
        )
      },
      ("usage_kind", "kinds_property") => {
        let (code, kind) = docs::kind_code(spelling)?;

        let valid = [
          Context::Application,
          Context::Logical,
          Context::Physical,
          Context::Variable,
          Context::Array,
        ]
        .into_iter()
        .filter(|context| context.allows(&[kind]))
        .map(Context::name)
        .collect::<Vec<_>>()
        .join(", ");

        let name = docs::kind_name(kind);
        (leaf, format!("**`{code}` — {name}**\n\nallowed in {valid}"))
      },
      ("id", "id_property") => (leaf, self.id_doc(parent).to_owned()),
      (_, "size_property" | "range_property" | "exponent_property" | "flag") => {
        (leaf, format!("**`{spelling}`**\n\n{}", docs::property(PropertyKind::parse(spelling)?)?))
      },
      ("no_padding", _) => (leaf, format!("**`{spelling}`**\n\n{}", docs::NO_PADDING)),
      _ => (leaf, format!("**`{spelling}`**\n\n{}", docs::keyword(parent.kind(), spelling)?)),
    };

    Some((node, description))
  }

  fn atom(&self, leaf: Node<'_>, parent: Node<'_>) -> Option<String> {
    match parent.kind() {
      "usage_reference" | "usage_selector" if field(parent, "page", leaf) => self.page(leaf),
      "usage_reference" | "usage_selector" if field(parent, "usage", leaf) => self.usage(leaf, parent),
      "usage_list" | "raw_usage_list" | "usage_range" => self.usage(leaf, parent.parent()?),
      "raw_page" if field(parent, "id", leaf) => {
        let Atom::Id(id) = self.parse_atom(leaf)? else {
          return None;
        };
        Some(format!(
          "**raw usage page `0x{id:04X}`**\n\nsubsequent numeric usages bypass catalog and usage kind checks"
        ))
      },
      "usage_page_declaration" | "usage_declaration" if field(parent, "name", leaf) => self.declaration(leaf, parent),
      "signed_range" | "id_property" | "size_property" | "exponent_property" | "exact_item" => self.number(leaf),
      _ => None,
    }
  }

  fn page(&self, node: Node<'_>) -> Option<String> {
    let atom = self.parse_atom(node)?;
    let Some(page) = self.analysis.page(&atom) else {
      return Some(format!(
        "**unresolved usage page**\n\nusage page {} is missing from standard HID tables and this descriptor",
        atom_label(&atom)
      ));
    };

    let mut label = format!(
      "**{}** · usage page `0x{:04X}`\n\n{}",
      markdown(page.name),
      page.id,
      origin(page.is_document_local())
    );

    if let Some(generator) = page.generator() {
      label.push_str(&format!(
        "\n\ngenerated usage family: {} (`0x{:04X}` through `0x{:04X}`)",
        markdown(generator.name_prefix),
        generator.start_id,
        generator.end_id
      ));
    }

    Some(label)
  }

  fn usage(&self, leaf: Node<'_>, selector: Node<'_>) -> Option<String> {
    let usage = self.parse_atom(leaf)?;
    let page = selector.child_by_field_name("page")?;
    if page.kind() == "raw_page" {
      let Atom::Id(page_id) = self.parse_atom(page.child_by_field_name("id")?)? else {
        return None;
      };

      let Atom::Id(id) = usage else { return None };
      return Some(format!(
        "**raw usage `0x{id:04X}`** · page `0x{page_id:04X}`\n\nselection bypasses catalog and usage kind checks"
      ));
    }

    let page_atom = self.parse_atom(page)?;
    let Some(page) = self.analysis.page(&page_atom) else {
      return Some(format!(
        "**unresolved usage**\n\ncannot look up {} until usage page {} resolves",
        atom_label(&usage),
        atom_label(&page_atom)
      ));
    };

    let Some(usage) = page.usage(&usage) else {
      return Some(format!(
        "**unresolved usage**\n\nusage {} is not defined on {} (page `0x{:04X}`)",
        atom_label(&usage),
        markdown(page.name),
        page.id
      ));
    };

    let mut label = format!(
      "**{}** · usage `0x{:04X}`\n\npage: {} (`0x{:04X}`)\n\nkinds: {}\n\n{}",
      markdown(&usage.name),
      usage.id,
      markdown(page.name),
      page.id,
      kinds(usage.kinds),
      origin(usage.document_local),
    );

    if !usage.document_local
      && let Some(prose) = self.descriptions.get(page.id, usage.id, page.generator().is_some())
    {
      append_prose(&mut label, prose);
    }

    Some(label)
  }

  fn declaration(&self, leaf: Node<'_>, owner: Node<'_>) -> Option<String> {
    let Atom::Name(name) = self.parse_atom(leaf)? else {
      return None;
    };

    let attributes = owner
      .named_children(&mut owner.walk())
      .find(|node| matches!(node.kind(), "id_attributes" | "usage_attributes"))?;

    let id = attributes.named_children(&mut attributes.walk()).find(|node| node.kind() == "id_property")?;

    let num = parse_unsigned(self.text(id.child_by_field_name("value")?)?)?;
    let mut desc = if owner.kind() == "usage_page_declaration" {
      format!(
        "**{}** · usage page `0x{num:04X}`\n\npage declared in this descriptor\n\nextends a standard page only when name and ID both match",
        markdown(&name)
      )
    } else {
      format!("**{}** · usage `0x{num:04X}`\n\nusage declared in this descriptor", markdown(&name))
    };

    if let Some(list) = attributes.named_children(&mut attributes.walk()).find(|node| node.kind() == "kinds_property") {
      let names: Vec<_> = list
        .named_children(&mut list.walk())
        .filter(|n| n.kind() == "usage_kind")
        .filter_map(|n| docs::kind_code(self.text(n)?))
        .take(USAGE_KINDS.len())
        .map(|(code, kind)| format!("`{code}` ({})", docs::kind_name(kind)))
        .collect();

      if !names.is_empty() {
        desc.push_str(&format!("\n\nkinds: {}", names.join(", ")));
      }
    }

    Some(desc)
  }

  fn usage_range(&self, node: Node<'_>) -> Option<String> {
    let Atom::Id(start) = self.parse_atom(node.child_by_field_name("start")?)? else {
      return None;
    };
    let Atom::Id(end) = self.parse_atom(node.child_by_field_name("end")?)? else {
      return None;
    };

    let count = end
      .checked_sub(start)
      .map(|diff| format!("{} IDs", u32::from(diff) + 1))
      .unwrap_or_else(|| "reversed range".into());

    let raw = node.parent()?.child_by_field_name("page")?.kind() == "raw_page";

    let hint = if raw {
      "selection bypasses catalog and usage kind checks"
    } else {
      "each ID must resolve on selected page"
    };
    Some(format!("**inclusive usage range** · {count}\n\n`0x{start:04X}` through `0x{end:04X}`\n\n{hint}"))
  }

  fn bounds(&self, node: Node<'_>) -> Option<String> {
    let start = self.signed(node.child_by_field_name("start")?)?;
    let end = self.signed(node.child_by_field_name("end")?)?;

    let kind = self.named_property(node.parent()?)?;

    Some(format!("**`{start}..={end}`**\n\n{}", docs::property(kind)?))
  }

  fn number(&self, node: Node<'_>) -> Option<String> {
    let owner = node.parent()?;

    let value = self.signed(node)?;

    let detail = match owner.kind() {
      "signed_range" if field(owner, "start", node) || field(owner, "end", node) => {
        let kind = self.named_property(owner.parent()?)?;
        let name = kind.name();
        let bound = if field(owner, "start", node) { "minimum" } else { "maximum" };
        format!("inclusive `{name}` {bound}\n\n{}", docs::property(kind)?)
      },
      "id_property" if field(owner, "value", node) => self.id_doc(owner).into(),
      "size_property" if field(owner, "value", node) => docs::property(self.named_property(owner)?)?.into(),
      "exponent_property" if field(owner, "value", node) => docs::property(PropertyKind::UnitExponent)?.into(),
      "exact_item" if field(owner, "value", node) => {
        let bits = width(self.text(owner.child_by_field_name("width")?)?)?;
        let (title, _) = docs::exact_tag(self.text(owner.child_by_field_name("tag")?)?)?;
        format!(
          "raw unsigned payload of {bits} bits for **{title}**\n\nexact mode skips catalog lookup and HID state validation"
        )
      },
      _ => return None,
    };

    let label = if value.starts_with('-') {
      format!("`{value}`")
    } else {
      let value = value.parse::<u128>().ok()?;
      format!("`{value}` (`0x{value:X}`)")
    };

    Some(format!("**{label}**\n\n{detail}"))
  }

  fn signed(&self, node: Node<'_>) -> Option<String> {
    if node.kind() == "negative_integer" {
      let digits = node.named_children(&mut node.walk()).find(|child| child.kind() == "integer_literal")?;

      Some(format!("-{}", parse_unsigned(self.text(digits)?)?))
    } else {
      Some(parse_unsigned(self.text(node)?)?.to_string())
    }
  }

  fn id_doc(&self, node: Node<'_>) -> &'static str {
    match node.parent().map(|node| node.kind()) {
      Some("report_attributes") => {
        "sets ID for numbered report (`1..=255`)\n\nomit for unnumbered reports but do not mix numbered and unnumbered reports in one descriptor\n\npayload size excludes ID byte"
      },
      Some("id_attributes") => "sets usage page ID in `1..=65535`",
      Some("usage_attributes") => "sets usage ID in `1..=65535` within its page",
      _ => "sets numeric HID identifier for declaration",
    }
  }

  fn text(&self, node: Node<'_>) -> Option<&str> {
    (!node.is_missing()).then(|| self.text.get(node.byte_range())).flatten()
  }

  fn parse_atom(&self, node: Node<'_>) -> Option<Atom> {
    parse_atom(self.text(node)?)
  }

  fn named_property(&self, node: Node<'_>) -> Option<PropertyKind> {
    PropertyKind::parse(self.text(node.child_by_field_name("name")?)?)
  }
}

fn field(parent: Node<'_>, field: &str, node: Node<'_>) -> bool {
  parent.child_by_field_name(field) == Some(node)
}

fn width(spelling: &str) -> Option<u32> {
  Some(match spelling {
    "u8" => 8,
    "u16" => 16,
    "u32" => 32,
    _ => return None,
  })
}

fn origin(local: bool) -> String {
  if local {
    "catalog entry declared in this descriptor".into()
  } else {
    let (major, minor, patch) = HUT_VERSION;
    format!("USB HID Usage Tables {major}.{minor}.{patch}")
  }
}

fn kinds(kinds: &[UsageKind]) -> String {
  kinds
    .iter()
    .filter_map(|&kind| {
      USAGE_KINDS
        .iter()
        .find(|(_, entry)| *entry == kind)
        .map(|&(code, _)| format!("`{code}` ({})", docs::kind_name(kind)))
    })
    .collect::<Vec<_>>()
    .join(", ")
}

fn atom_label(atom: &Atom) -> String {
  match atom {
    Atom::Id(id) => format!("`0x{id:04X}`"),
    Atom::Name(name) => markdown(name),
  }
}

fn append_prose(label: &mut String, prose: &str) {
  const MAX_CHARS: usize = 3_000;
  label.push_str("\n\n");

  let mut chars = prose.trim().chars();

  for ch in chars.by_ref().take(MAX_CHARS) {
    if ch.is_ascii_punctuation() {
      label.push('\\');
    }

    if ch == '\n' || !ch.is_control() {
      label.push(ch);
    }
  }

  if chars.next().is_some() {
    label.push('…');
  }
}

fn markdown(name: &str) -> String {
  let mut escaped = String::new();

  let mut chars = name.chars();

  for ch in chars.by_ref().take(160) {
    if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
      escaped.push(' ');
    } else {
      if ch.is_ascii_punctuation() {
        escaped.push('\\');
      }

      escaped.push(ch);
    }
  }

  if chars.next().is_some() {
    escaped.push('…');
  }

  escaped
}
