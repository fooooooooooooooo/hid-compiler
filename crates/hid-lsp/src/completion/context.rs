use std::ops::Range;

use hid::Atom;
use hid::catalog::Context;
use hid::model::{FieldKind, PropertyKind};
use hid_dsl::parse_atom;
use tree_sitter::Node;

use super::scan::{self, Kind, Token};

pub const EXACT_TAGS: &[&str] = &[
  "usage_page",
  "usage",
  "usage_min",
  "usage_max",
  "logical_min",
  "logical_max",
  "report_id",
  "report_size",
  "report_count",
  "input",
  "output",
  "feature",
  "physical_min",
  "physical_max",
  "unit_exponent",
  "unit",
];

// only these properties have DSL field attribute syntax
const FIELD_PROPERTIES: &[PropertyKind] = &[
  PropertyKind::Bits,
  PropertyKind::Logical,
  PropertyKind::Count,
  PropertyKind::Physical,
  PropertyKind::Unit,
  PropertyKind::UnitExponent,
  PropertyKind::PadTo,
  PropertyKind::NoPadding,
  PropertyKind::Relative,
  PropertyKind::NullState,
  PropertyKind::BufferedBytes,
  PropertyKind::LegacyRange,
];

pub enum Slot<'a> {
  Page,
  Usage(Atom, Context),
  Attribute(Vec<&'static str>),
  FieldProperty(Vec<PropertyKind>),
  Kind(Vec<&'a str>),
  ExactTag,
  ExactWidth,
}

pub struct Site<'a> {
  pub span: Range<usize>,
  pub prefix: &'a str,
  pub slot: Slot<'a>,
}

pub fn site<'a>(text: &'a str, root: Node<'_>, at: usize) -> Option<Site<'a>> {
  let tokens = scan::scan(text, root, at)?;

  if tokens.iter().any(|token| match token.kind {
    Kind::Comment { closed } => token.span.start <= at && (at < token.span.end || !closed && at == token.span.end),
    _ => false,
  }) {
    return None;
  }

  let tokens: Vec<_> = tokens.into_iter().filter(|token| !matches!(token.kind, Kind::Comment { .. })).collect();

  let active = tokens.iter().position(|token| token.atom() && token.span.start <= at && at <= token.span.end);

  let split = active.unwrap_or_else(|| tokens.partition_point(|token| token.span.end <= at));

  let span = active.map_or(at..at, |index| tokens[index].span.clone());

  let left = &tokens[..split];

  let right = &tokens[split + usize::from(active.is_some())..];

  let ancestor = root.descendant_for_byte_range(at, at);

  let slot = if exact(root) {
    match left.last()?.text {
      ":" if left.len() >= 2 && EXACT_TAGS.contains(&left[left.len() - 2].text) => Slot::ExactWidth,
      "{" | ";" | "}" => Slot::ExactTag,
      _ => return None,
    }
  } else if let Some(open) = attribute_open(left) {
    attribute_slot(&left[open + 1..], right, left[open - 1].text == "!")?
  } else if left.last().is_some_and(|token| token.text == "..=")
    || right.first().is_some_and(|token| token.text == "..=")
  {
    return None;
  } else {
    let from_tree = || selector_in_tree(ancestor, text, &span, left);

    let from_tokens = || selector_in_tokens(left, right);

    if root.has_error() {
      from_tokens().or_else(|| from_tree().flatten())?
    } else {
      from_tree().unwrap_or_else(from_tokens)?
    }
  };

  Some(Site {
    prefix: text.get(span.start..at)?,
    span,
    slot,
  })
}

fn exact(root: Node<'_>) -> bool {
  let mut node = root;

  for _ in 0..4 {
    if matches!(node.kind(), "exact_descriptor" | "exact") {
      return true;
    }

    let Some(child) = node.children(&mut node.walk()).find(|child| !child.is_extra() || child.is_error()) else {
      return false;
    };

    node = child;
  }

  false
}

fn context(keyword: &str) -> Option<Context> {
  Some(match keyword {
    "application" => Context::Application,
    "logical" => Context::Logical,
    "physical" => Context::Physical,
    "variable" => Context::Variable,
    "array" => Context::Array,
    _ => return None,
  })
}

fn selector_in_tree(
  mut node: Option<Node<'_>>,
  text: &str,
  active: &Range<usize>,
  left: &[Token<'_>],
) -> Option<Option<Slot<'static>>> {
  while let Some(current) = node {
    node = current.parent();

    if !matches!(current.kind(), "usage_reference" | "usage_selector") {
      continue;
    }

    let declaration = node?;

    let context = declaration.children(&mut declaration.walk()).find_map(|child| context(child.kind()))?;

    let page = current.child_by_field_name("page")?;

    if page.kind() == "raw_page" {
      return Some(None);
    }

    if page.start_byte() == active.start && active.end <= page.end_byte() {
      return Some(Some(Slot::Page));
    }

    let usage = current.child_by_field_name("usage")?;

    if usage.kind() == "usage_range" {
      return Some(None);
    }

    if left.last().is_none_or(|token| !matches!(token.text, ":" | "[" | ",")) {
      return None;
    }

    let page = parse_atom(text.get(page.byte_range())?)?;
    return Some(Some(Slot::Usage(page, context)));
  }

  None
}

fn selector_in_tokens(left: &[Token<'_>], right: &[Token<'_>]) -> Option<Slot<'static>> {
  let start = left.iter().rposition(|token| matches!(token.text, "{" | "}" | ";")).map_or(0, |i| i + 1);

  let (index, context) = left[start..]
    .iter()
    .enumerate()
    .rev()
    .find_map(|(i, token)| Some((start + i, context(token.text)?)))?;

  let suffix = &left[index + 1..];

  if suffix.is_empty() {
    return Some(Slot::Page);
  }

  if suffix[0].text == "raw" || right.first().is_some_and(|token| token.text == "..=") {
    return None;
  }

  let [page, colon, rest @ ..] = suffix else { return None };

  if colon.text != ":" || !page.atom() {
    return None;
  }

  let list_slot = rest.first().is_some_and(|token| token.text == "[")
    && rest.last().is_some_and(|token| matches!(token.text, "[" | ","))
    && rest[1..].iter().all(|token| token.atom() || token.text == ",");

  if !rest.is_empty() && !list_slot {
    return None;
  }

  Some(Slot::Usage(parse_atom(page.text)?, context))
}

fn attribute_open(left: &[Token<'_>]) -> Option<usize> {
  let mut depth = 0;

  for (i, token) in left.iter().enumerate().rev() {
    match token.text {
      "]" => depth += 1,
      "[" if depth > 0 => depth -= 1,
      "[" => {
        let is_attribute = i.checked_sub(1).is_some_and(|j| left[j].text == "#")
          || i >= 2 && left[i - 1].text == "!" && left[i - 2].text == "#";

        return is_attribute.then_some(i);
      },
      ";" | "{" | "}" if depth == 0 => return None,
      _ => {},
    }
  }

  None
}

fn attribute_slot<'a>(left: &[Token<'a>], right: &[Token<'a>], root_attributes: bool) -> Option<Slot<'a>> {
  let mut parens = 0usize;
  let mut name = None;

  let mut seen = Vec::new();
  let mut previous = None;

  for token in left {
    match token.text {
      "(" => {
        if parens == 0 {
          name = previous;
        }

        parens += 1;
      },
      ")" => parens = parens.saturating_sub(1),
      _ if parens == 0 && token.atom() => seen.push(token.text),
      _ => {},
    }

    previous = Some(token.text);
  }

  if parens > 0 {
    if parens != 1 || name != Some("kinds") || !matches!(previous, Some("(" | ",")) {
      return None;
    }

    let start = left.iter().rposition(|token| token.text == "(")?;

    let names = left[start + 1..]
      .iter()
      .chain(right.iter().take_while(|token| token.text != ")"))
      .filter(|token| token.atom())
      .map(|token| token.text)
      .collect();

    return Some(Slot::Kind(names));
  }

  if previous.is_some_and(|token| token != ",") {
    return None;
  }

  let mut owner = None;

  for (i, token) in right.iter().enumerate() {
    match token.text {
      "(" => parens += 1,
      ")" => parens = parens.saturating_sub(1),
      "]" if parens == 0 => {
        owner = right.get(i + 1).map(|token| token.text);

        break;
      },
      ";" | "{" | "}" if parens == 0 => break,
      _ if parens == 0 && token.atom() => seen.push(token.text),
      _ => {},
    }
  }

  let names: &[&str] = match owner {
    _ if root_attributes => &["no_padding"],
    Some("usage_page") => &["id"],
    Some("usage") => &["id", "kinds"],
    Some("input" | "output" | "feature") => &["id", "no_padding"],
    Some("application" | "logical" | "physical") => &["no_padding"],
    _ => {
      let field = owner.and_then(FieldKind::parse).unwrap_or(FieldKind::Variable);
      let seen: Vec<_> = seen.into_iter().filter_map(PropertyKind::parse).collect();
      let kinds = FIELD_PROPERTIES.iter().copied().filter(|kind| kind.allows(field) && !seen.contains(kind));
      return Some(Slot::FieldProperty(kinds.collect()));
    },
  };

  Some(Slot::Attribute(names.iter().copied().filter(|name| !seen.contains(name)).collect()))
}
