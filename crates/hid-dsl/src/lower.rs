use hid::catalog::parse_kind;
use hid::model::{
  Bounds, Collection, CollectionKind, Direction, DraftReportId, Exact, ExactTag, ExactWidth, Field, FieldItem,
  FieldKind, LayoutItem, PageAtom, PageDecl, Property, PropertyKind, Report, Selector, Structured, UsageDecl, Usages,
};
use hid::validate::{MAX_NESTING, Recovery};
use hid::{Atom, Location, Step};
use tree_sitter::Node;

use crate::{Diagnostic, DiagnosticCode, Span};

pub struct Lower<'a> {
  text: &'a str,
  pub diagnostics: Vec<Diagnostic>,
  pub spans: Vec<(Location, Span)>,
  pub recovery: Recovery,
}

impl<'a> Lower<'a> {
  pub fn new(text: &'a str, root: Node<'_>) -> Self {
    Self {
      text,
      diagnostics: Vec::new(),
      spans: vec![(Location::default(), root.byte_range())],
      recovery: Recovery::new(root.has_error()),
    }
  }

  fn token(&self, node: Node<'_>) -> Option<&'a str> {
    self.text.get(node.byte_range())
  }

  fn decode<T>(&self, node: Node<'_>, decode: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    if node.is_missing() {
      return None;
    }

    self.token(node).and_then(decode)
  }

  fn record(&mut self, path: Location, node: Node<'_>) {
    self.spans.push((path, node.byte_range()));
  }

  fn items<T>(
    &mut self,
    body: Node<'_>,
    path: &Location,
    kinds: &[&str],
    step: impl Fn(usize) -> Step,
    mut lower: impl FnMut(&mut Self, Node<'_>, &Location) -> Option<T>,
  ) -> Vec<T> {
    let mut items = Vec::new();
    let nodes = declarations(body, kinds);

    let mut cursor = body.walk();
    let mut gaps = body
      .children(&mut cursor)
      .filter(|child| {
        child.is_error()
          && declarations(*child, kinds).is_empty()
          && !(body.kind() == "layout_block" && followed_by_report_id_recovery(*child))
      })
      .peekable();

    let tracks_children = matches!(step(0), Step::Child(_) | Step::Application(_) | Step::Usage(_));
    // root `ERROR` nodes can wrap unrelated top-level syntax such as custom pages
    let check_gaps = matches!(body.kind(), "layout_block" | "field_block" | "usage_page_declaration");

    for node in nodes {
      if check_gaps && gaps.peek().is_some_and(|gap| gap.end_byte() <= node.start_byte()) {
        self.recovery.mark_missing_child(path, items.len());
        while gaps.peek().is_some_and(|gap| gap.end_byte() <= node.start_byte()) {
          gaps.next();
        }
      }

      let index = step(items.len());
      let item_path = path.child(index);
      let checkpoint = self.spans.len();

      if let Some(item) = lower(self, node, &item_path) {
        self.record(item_path, node);
        items.push(item);
      } else {
        // reuse this index for the next successfully lowered item
        self.spans.truncate(checkpoint);
        self.recovery.incomplete = true;
        if tracks_children {
          self.recovery.mark_missing_child(path, items.len());
        }
      }
    }

    if check_gaps && gaps.next().is_some() {
      self.recovery.mark_missing_child(path, items.len());
    }

    items
  }

  pub fn error(&mut self, code: DiagnosticCode, span: Span, message: impl Into<String>) {
    self.recovery.incomplete = true;
    self.diagnostics.push(Diagnostic::new(code, span, message));
  }

  fn nesting_ok(&mut self, node: Node<'_>, depth: usize) -> bool {
    if depth < MAX_NESTING {
      return true;
    }

    let start = node.start_byte();

    self.error(
      DiagnosticCode::NestingLimit,
      start..start,
      format!("collection nesting exceeds {MAX_NESTING} levels"),
    );

    false
  }

  pub fn structured(&mut self, node: Node<'_>) -> Structured {
    let root = Location::default();

    let no_padding = self.no_padding(child(node, "root_attributes"), &root);

    let pages = self.items(node, &root, &["usage_page_declaration"], Step::Page, Self::page_decl);

    let applications = self.items(node, &root, &["application"], Step::Application, |lower, node, path| {
      lower.layout_collection(node, path, 0)
    });

    Structured {
      optimize: true,
      no_padding,
      pages,
      applications,
    }
  }

  fn page_decl(&mut self, node: Node<'_>, path: &Location) -> Option<PageDecl> {
    let attributes = child(node, "id_attributes")?;
    let name_node = node.child_by_field_name("name")?;

    let name = self.name(name_node)?;
    let id = self.id(attributes, path)?;

    self.record(path.child(Step::Name), name_node);

    let usages = self.items(node, path, &["usage_declaration"], Step::Usage, Self::usage_decl);

    Some(PageDecl { id, name, usages })
  }

  fn usage_decl(&mut self, node: Node<'_>, path: &Location) -> Option<UsageDecl> {
    if node.has_error() {
      return None;
    }

    let attributes = child(node, "usage_attributes")?;
    let id = self.id(attributes, path)?;

    let name_node = node.child_by_field_name("name")?;
    let name = self.name(name_node)?;

    self.record(path.child(Step::Name), name_node);

    let kinds = child(attributes, "kinds_property")?;

    let mut valid = true;
    let mut decoded = Vec::new();

    for token in declarations(kinds, &["usage_kind"]) {
      if let Some(kind) = self.decode(token, parse_kind) {
        self.record(path.child(Step::UsageKind(decoded.len())), token);
        decoded.push(kind);
      } else {
        valid = false;
        self.error(DiagnosticCode::UnknownUsageKind, token.byte_range(), "unknown HID usage kind");
      }
    }

    valid.then_some(UsageDecl {
      id,
      name,
      kinds: decoded,
    })
  }

  fn id(&mut self, attributes: Node<'_>, path: &Location) -> Option<i128> {
    if attributes.has_error() {
      return None;
    }

    let node = child(attributes, "id_property")?.child_by_field_name("value")?;
    let value = self.uint(node)?;

    self.record(path.child(Step::Id), node);

    Some(value)
  }

  fn layout_collection(&mut self, node: Node<'_>, path: &Location, depth: usize) -> Option<Collection<LayoutItem>> {
    self.collection(node, path, depth, |lower, body| {
      lower.items(body, path, &["layout_collection", "report"], Step::Child, |lower, item, path| {
        if item.kind() == "report" {
          lower.report(item, path, depth + 1)
        } else {
          lower.layout_collection(item, path, depth + 1).map(LayoutItem::Collection)
        }
      })
    })
  }

  fn field_items(&mut self, body: Node<'_>, path: &Location, depth: usize) -> Vec<FieldItem> {
    self.items(body, path, &["field_collection", "report_field"], Step::Child, |lower, node, path| {
      if node.kind() == "field_collection" {
        lower
          .collection(node, path, depth, |lower, body| lower.field_items(body, path, depth + 1))
          .map(FieldItem::Collection)
      } else {
        lower.field(node, path).map(FieldItem::Field)
      }
    })
  }

  fn collection<T>(
    &mut self,
    node: Node<'_>,
    path: &Location,
    depth: usize,
    children: impl FnOnce(&mut Self, Node<'_>) -> Vec<T>,
  ) -> Option<Collection<T>> {
    let mut cursor = node.walk();

    let keyword = node
      .children(&mut cursor)
      .find(|child| !child.is_missing() && CollectionKind::parse(child.kind()).is_some())?;

    let kind = self.decode(keyword, CollectionKind::parse)?;
    let body = node.child_by_field_name("body")?;

    if !self.nesting_ok(node, depth) {
      return None;
    }

    self.record(path.child(Step::Kind), keyword);

    let selector = match node.child_by_field_name("usage") {
      Some(node) => Some(self.lower_selector(node, path)),
      None if kind == CollectionKind::Application && node.has_error() => Some(Selector::Unresolved),
      None => None,
    };

    let no_padding = self.no_padding(child(node, "block_attributes"), path);
    let children = children(self, body);

    Some(Collection {
      kind,
      selector,
      no_padding,
      children,
    })
  }

  fn report(&mut self, node: Node<'_>, path: &Location, depth: usize) -> Option<LayoutItem> {
    let direction_node = node.child_by_field_name("direction");
    let direction = direction_node.and_then(|node| self.decode(node, Direction::parse));

    if let Some(direction_node) = direction_node {
      self.record(path.child(Step::Direction), direction_node);
    }

    let body = node.child_by_field_name("body")?;
    let attributes = child(node, "report_attributes");
    let mut cursor = node.walk();
    let malformed_header = node
      .children(&mut cursor)
      .take_while(|child| child.start_byte() < body.start_byte())
      .any(|child| child.has_error() || child.is_missing());

    let id = match attributes {
      Some(attributes) => self.id(attributes, path).map_or(DraftReportId::Unknown, DraftReportId::Numbered),
      None if malformed_header || recovered_id_before(node) => DraftReportId::Unknown,
      None => DraftReportId::Unnumbered,
    };

    let no_padding = self.no_padding(attributes.or_else(|| child(node, "block_attributes")), path);
    let children = self.field_items(body, path, depth);

    match (direction, id) {
      (Some(direction), DraftReportId::Numbered(id)) if !malformed_header => Some(LayoutItem::Report(Report {
        direction,
        id: Some(id),
        no_padding,
        children,
      })),
      (Some(direction), DraftReportId::Unnumbered) => Some(LayoutItem::Report(Report {
        direction,
        id: None,
        no_padding,
        children,
      })),
      _ => {
        self.recovery.incomplete = true;
        if malformed_header {
          self.recovery.mark_missing_child(path, 0);
        }

        Some(LayoutItem::UnresolvedReport {
          direction,
          id,
          no_padding,
          children,
        })
      },
    }
  }

  fn field(&mut self, node: Node<'_>, path: &Location) -> Option<Field> {
    let kind_node = node.child_by_field_name("kind")?;
    let kind = self.decode(kind_node, FieldKind::parse)?;
    self.record(path.child(Step::Kind), kind_node);

    let mut properties = Vec::new();
    if let Some(attributes) = child(node, "field_attributes") {
      if attributes.has_error() {
        self.recovery.mark_incomplete_properties(path);
      }

      for property in declarations(attributes, &["size_property", "range_property", "exponent_property", "flag"]) {
        let anchor = path.child(Step::Property(properties.len()));
        let checkpoint = self.spans.len();

        if let Some(property) = self.property(property, &anchor) {
          properties.push(property);
        } else {
          self.spans.truncate(checkpoint);
          self.recovery.mark_incomplete_properties(path);
        }
      }
    } else {
      self.recovery.mark_incomplete_properties(path);
    }

    let selector = node
      .child_by_field_name("usage")
      .map_or_else(|| Selector::Unresolved, |node| self.lower_selector(node, path));
    if matches!(selector, Selector::Unresolved) {
      self.recovery.incomplete = true;
    }

    Some(Field {
      kind,
      properties,
      selector,
    })
  }

  fn property(&mut self, node: Node<'_>, path: &Location) -> Option<Property> {
    let value_node = || node.child_by_field_name("value");
    self.record(path.clone(), node);
    let value_path = path.child(Step::Value);
    if let Some(value) = value_node() {
      self.record(value_path.clone(), value);
    }

    let kind = match node.kind() {
      "size_property" | "range_property" => self.decode(node.child_by_field_name("name")?, PropertyKind::parse)?,
      "exponent_property" => PropertyKind::UnitExponent,
      "flag" => self.decode(node, PropertyKind::parse)?,
      _ => return None,
    };

    let value = (|| {
      Some(match kind {
        PropertyKind::Bits => Property::Bits(self.uint(value_node()?)?),
        PropertyKind::Count => Property::Count(self.uint(value_node()?)?),
        PropertyKind::Unit => Property::Unit(self.uint(value_node()?)?),
        PropertyKind::PadTo => Property::PadTo(self.uint(value_node()?)?),
        PropertyKind::Logical | PropertyKind::Physical => {
          let range = value_node()?;
          let start_node = range.child_by_field_name("start")?;
          let end_node = range.child_by_field_name("end")?;
          self.record(value_path.child(Step::Start), start_node);
          self.record(value_path.child(Step::End), end_node);

          let bounds = Bounds {
            start: self.signed(start_node)?,
            end: self.signed(end_node)?,
          };

          if kind == PropertyKind::Logical { Property::Logical(bounds) } else { Property::Physical(bounds) }
        },
        PropertyKind::UnitExponent => Property::UnitExponent(self.signed(value_node()?)?),
        PropertyKind::NoPadding => Property::NoPadding,
        PropertyKind::Relative => Property::Relative,
        PropertyKind::NullState => Property::NullState,
        PropertyKind::BufferedBytes => Property::BufferedBytes,
        PropertyKind::LegacyRange => Property::LegacyRange,
        _ => return None,
      })
    })();

    Some(value.unwrap_or_else(|| {
      self.recovery.incomplete = true;
      Property::Unresolved(kind)
    }))
  }

  fn name(&mut self, node: Node<'_>) -> Option<String> {
    if node.is_missing() || node.has_error() {
      return None;
    }

    if node.kind() == "identifier" {
      return self.decode(node, |name| Some(name.to_owned()));
    }

    self.decode(node, string_literal).or_else(|| {
      self.error(DiagnosticCode::InvalidString, node.byte_range(), "expected an unsuffixed Rust string literal");
      None
    })
  }

  fn hid_id(&mut self, node: Node<'_>) -> Option<u16> {
    let value = self.uint(node)?;
    let Ok(value) = u16::try_from(value) else {
      self.error(
        DiagnosticCode::UsageIdOutOfRange,
        node.byte_range(),
        "usage page and usage IDs must fit in `u16` (`0..=65535`)",
      );
      return None;
    };

    Some(value)
  }

  fn atom(&mut self, node: Node<'_>) -> Option<Atom> {
    if node.kind() == "integer_literal" {
      self.hid_id(node).map(Atom::Id)
    } else {
      self.name(node).map(Atom::Name)
    }
  }

  fn lower_selector(&mut self, node: Node<'_>, owner: &Location) -> Selector {
    self.selector(node, owner).unwrap_or_else(|| {
      self.recovery.incomplete = true;
      self.record(owner.child(Step::Selector), node);
      Selector::Unresolved
    })
  }

  fn selector(&mut self, node: Node<'_>, owner: &Location) -> Option<Selector> {
    if node.has_error() {
      return None;
    }

    let path = owner.child(Step::Selector);
    let page_node = node.child_by_field_name("page")?;
    let page = if page_node.kind() == "raw_page" {
      let id_node = page_node.child_by_field_name("id")?;
      self.record(path.child(Step::UsagePage), id_node);
      PageAtom::Raw(self.hid_id(id_node)?)
    } else {
      self.record(path.child(Step::UsagePage), page_node);
      PageAtom::Checked(self.atom(page_node)?)
    };

    let values = node.child_by_field_name("usage")?;
    let usages = match values.kind() {
      "raw_usage_list" | "usage_list" => Usages::List(
        declarations(values, &["identifier", "integer_literal", "string_literal", "raw_string_literal"])
          .into_iter()
          .enumerate()
          .map(|(i, node)| {
            self.record(path.child(Step::SelectUsage(i)), node);
            self.atom(node)
          })
          .collect::<Option<_>>()?,
      ),
      "usage_range" => {
        let start_node = values.child_by_field_name("start")?;
        let end_node = values.child_by_field_name("end")?;
        let range = path.child(Step::Value);
        self.record(range.clone(), values);
        self.record(range.child(Step::Start), start_node);
        self.record(range.child(Step::End), end_node);
        Usages::Range(Bounds {
          start: self.hid_id(start_node)?,
          end: self.hid_id(end_node)?,
        })
      },
      _ => {
        self.record(path.child(Step::SelectUsage(0)), values);
        Usages::One(self.atom(values)?)
      },
    };

    self.record(path, node);
    Some(Selector::OnPage { page, usages })
  }

  fn signed(&mut self, node: Node<'_>) -> Option<i128> {
    if node.kind() == "negative_integer" {
      self.number(node, child(node, "integer_literal")?, true)
    } else {
      self.uint(node)
    }
  }

  fn uint(&mut self, node: Node<'_>) -> Option<i128> {
    self.number(node, node, false)
  }

  fn number(&mut self, node: Node<'_>, digits: Node<'_>, negative: bool) -> Option<i128> {
    if node.has_error() || node.is_missing() {
      return None;
    }

    let span = node.byte_range();
    let magnitude = match integer_literal(self.token(digits)?) {
      Ok(value) => Some(value),
      Err(IntegerError::Overflow) => None,
      Err(IntegerError::Invalid) => {
        self.error(DiagnosticCode::InvalidInteger, span, "expected an unsuffixed Rust integer literal");
        return None;
      },
    };

    let value = match magnitude {
      Some(value) if negative && value == i128::MIN.unsigned_abs() => Some(i128::MIN),
      Some(value) => i128::try_from(value).ok().map(|value| if negative { -value } else { value }),
      _ => None,
    };

    let Some(value) = value else {
      self.error(DiagnosticCode::IntegerOverflow, span, "integer exceeds supported literal range");
      return None;
    };

    Some(value)
  }

  pub fn exact_items(&mut self, node: Node<'_>, path: &Location, depth: usize) -> Vec<Exact> {
    self.items(node, path, &["exact_collection", "exact_item"], Step::Child, |lower, node, path| {
      lower.exact(node, path, depth)
    })
  }

  fn exact(&mut self, node: Node<'_>, path: &Location, depth: usize) -> Option<Exact> {
    let value = if node.kind() == "exact_collection" {
      let kind = self.decode(node.child_by_field_name("kind")?, CollectionKind::parse)?;
      if !self.nesting_ok(node, depth) {
        return None;
      }

      Exact::Collection {
        kind,
        children: self.exact_items(node, path, depth + 1),
      }
    } else {
      if node.has_error() {
        return None;
      }

      let value_node = node.child_by_field_name("value")?;
      self.record(path.child(Step::Value), value_node);
      Exact::Item {
        tag: self.decode(node.child_by_field_name("tag")?, ExactTag::parse)?,
        width: self.decode(node.child_by_field_name("width")?, ExactWidth::parse)?,
        value: self.uint(value_node)?,
      }
    };

    Some(value)
  }

  fn no_padding(&mut self, attributes: Option<Node<'_>>, path: &Location) -> bool {
    if let Some(node) = attributes.filter(|node| !node.has_error()).and_then(|node| child(node, "no_padding")) {
      self.record(path.child(Step::NoPadding), node);
      true
    } else {
      false
    }
  }
}

// tree-sitter can leave attributes in an `ERROR` sibling before the report
fn recovered_id_before(node: Node<'_>) -> bool {
  let mut current = node;

  loop {
    if previous_declaration(current).is_some_and(recovered_id) {
      return true;
    }

    let Some(parent) = current.parent().filter(Node::is_error) else {
      return false;
    };
    current = parent;
  }
}

fn previous_declaration(mut node: Node<'_>) -> Option<Node<'_>> {
  loop {
    node = node.prev_named_sibling()?;
    if !node.is_extra() || node.is_error() {
      return Some(node);
    }
  }
}

fn followed_by_report_id_recovery(node: Node<'_>) -> bool {
  if !recovered_id(node) {
    return false;
  }

  let mut next = node;
  while let Some(sibling) = next.next_named_sibling() {
    if !sibling.is_extra() || sibling.is_error() {
      return sibling.kind() == "report";
    }
    next = sibling;
  }

  false
}

fn recovered_id(node: Node<'_>) -> bool {
  node.is_error()
    && (has_child(node, "id") || child(node, "id_property").is_some() || child(node, "report_attributes").is_some())
}

pub fn string_literal(text: &str) -> Option<String> {
  // normalize CRLF inside literals as Rust does before tokenization
  let normalized;
  let text = if text.contains("\r\n") {
    normalized = text.replace("\r\n", "\n");
    &normalized
  } else {
    text
  };

  let literal = syn::parse_str::<syn::LitStr>(text).ok()?;
  (literal.suffix().is_empty() && literal.token().to_string() == text).then(|| literal.value())
}

pub enum IntegerError {
  Invalid,
  Overflow,
}

// integer nodes already follow Rust radix and separator rules
// recheck for `parse_atom` with fixed-width arithmetic to bound work per digit
pub fn integer_literal(text: &str) -> Result<u128, IntegerError> {
  let (digits, base) = if let Some(digits) = text.strip_prefix("0x") {
    (digits, 16)
  } else if let Some(digits) = text.strip_prefix("0o") {
    (digits, 8)
  } else if let Some(digits) = text.strip_prefix("0b") {
    (digits, 2)
  } else if text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
    (text, 10)
  } else {
    return Err(IntegerError::Invalid);
  };

  let mut has_digit = false;
  let mut value = Some(0_u128);

  for digit in digits.chars().filter(|&c| c != '_') {
    let digit = digit.to_digit(base).ok_or(IntegerError::Invalid)?;
    has_digit = true;
    value = value.and_then(|value| value.checked_mul(u128::from(base))?.checked_add(u128::from(digit)));
  }

  if !has_digit {
    return Err(IntegerError::Invalid);
  }

  value.ok_or(IntegerError::Overflow)
}

pub fn has_child(node: Node<'_>, kind: &str) -> bool {
  let mut cursor = node.walk();
  node.children(&mut cursor).any(|child| child.kind() == kind && !child.is_missing())
}

fn child<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
  let mut cursor = node.walk();
  node.named_children(&mut cursor).find(|child| child.kind() == kind && !child.is_missing())
}

// tree-sitter recovery nodes can wrap complete declarations
// skip ordinary declarations to avoid collecting same-kind nodes from other scopes
pub fn declarations<'tree>(node: Node<'tree>, kinds: &[&str]) -> Vec<Node<'tree>> {
  let mut pending = Vec::new();
  let mut found = Vec::new();
  let mut cursor = node.walk();
  pending.extend(node.named_children(&mut cursor));
  pending.reverse();

  while let Some(node) = pending.pop() {
    if node.is_missing() {
      continue;
    }

    if kinds.contains(&node.kind()) {
      found.push(node);
    } else if node.is_error() {
      let start = pending.len();
      let mut cursor = node.walk();
      pending.extend(node.named_children(&mut cursor));
      pending[start..].reverse();
    }
  }

  found
}
