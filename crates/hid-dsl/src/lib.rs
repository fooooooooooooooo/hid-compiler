//! tree-sitter front end for HID descriptors

use hid::catalog::Catalog;
use hid::model::{Descriptor, DescriptorBuilder};
use hid::{Atom, Location};
use tree_sitter::{Parser, Tree};

pub use self::diagnostic_code::DiagnosticCode;
pub use self::parser::language;
use self::source_map::SourceMap;
pub use self::source_map::{Diagnostic, Span};
pub use self::syntax::errors as syntax_errors;

mod diagnostic_code;
mod lower;
mod parser;
mod source_map;
mod syntax;

/// semantic diagnostics, hints, and catalog from an editor parse tree
#[derive(Debug)]
pub struct Analysis {
  pub diagnostics: Vec<Diagnostic>,
  pub hints: Vec<Diagnostic>,
  catalog: Catalog,
}

/// decode an unsuffixed nonnegative integer with Rust radix prefixes and separators
pub fn parse_unsigned(text: &str) -> Option<u128> {
  lower::integer_literal(text).ok()
}

/// decode one complete DSL atom without catalog lookup
pub fn parse_atom(text: &str) -> Option<Atom> {
  let first = *text.as_bytes().first()?;

  match first {
    b'0'..=b'9' => u16::try_from(parse_unsigned(text)?).ok().map(Atom::Id),
    b'"' | b'r'
      if (text.starts_with('"') || text.starts_with("r\"") || text.starts_with("r#"))
        && matches!(text.as_bytes().last(), Some(b'"' | b'#')) =>
    {
      lower::string_literal(text).map(Atom::Name)
    },
    b'a'..=b'z' | b'A'..=b'Z' | b'_' if text != "_" && text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') => {
      Some(Atom::Name(text.to_owned()))
    },
    _ => None,
  }
}

/// parse, validate, and encode a complete HID descriptor
pub fn parse(text: &str) -> Result<Descriptor, Vec<Diagnostic>> {
  let mut parser = Parser::new();
  parser.set_language(&language()).expect("compiled HID grammar must match tree-sitter ABI");
  let tree = parser.parse(text, None).expect("uninterrupted HID parse");

  let root = tree.root_node();
  let mut diagnostics = syntax_errors(root, 100);
  if root.is_error() || root.has_error() || !diagnostics.is_empty() {
    return Err(diagnostics);
  }

  let Some(node) = descriptor_node(root) else {
    diagnostics.push(Diagnostic::new(DiagnosticCode::EmptyDescriptor, 0..0, "expected an HID descriptor"));
    return Err(diagnostics);
  };

  let mut lower = lower::Lower::new(text, root);
  let builder = lower_descriptor(&mut lower, node);

  if lower.recovery.incomplete && lower.diagnostics.is_empty() {
    lower.error(DiagnosticCode::IncompleteDescriptor, node.byte_range(), "expected a complete HID descriptor");
  }
  if !lower.diagnostics.is_empty() {
    return Err(lower.diagnostics);
  }

  let map = SourceMap::new(lower.spans);
  builder
    .build()
    .map_err(|error| error.failures.into_iter().map(|failure| map.locate(failure)).collect())
}

fn descriptor_node(root: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
  lower::declarations(root, &["exact_descriptor", "structured_descriptor"]).into_iter().next()
}

fn lower_descriptor(lower: &mut lower::Lower<'_>, node: tree_sitter::Node<'_>) -> DescriptorBuilder {
  if node.kind() == "exact_descriptor" || (node.is_error() && lower::has_child(node, "exact")) {
    DescriptorBuilder::exact(lower.exact_items(node, &Location::default(), 0))
  } else {
    DescriptorBuilder::structured(lower.structured(node))
  }
}

impl Analysis {
  pub fn new(text: &str, tree: &Tree) -> Self {
    let root = tree.root_node();
    let mut lower = lower::Lower::new(text, root);
    let builder = lower_descriptor(&mut lower, descriptor_node(root).unwrap_or(root));
    let analysis = builder.analyze(&lower.recovery);

    let map = SourceMap::new(lower.spans);
    let mut diagnostics = lower.diagnostics;
    diagnostics.extend(analysis.failures.into_iter().map(|failure| map.locate(failure)));
    diagnostics.sort_by_key(|diagnostic| (diagnostic.span.start, diagnostic.span.end, diagnostic.code.as_str()));

    let mut hints = Vec::new();
    if !lower.recovery.incomplete && diagnostics.is_empty() {
      hints.extend(analysis.facts.into_iter().filter_map(|fact| map.hint(fact)));
      hints.sort_by_key(|hint| hint.span.start);
    }

    Self {
      catalog: analysis.catalog,
      diagnostics,
      hints,
    }
  }

  pub fn pages(&self) -> impl Iterator<Item = hid::catalog::Page<'_>> {
    self.catalog.pages()
  }

  pub fn page(&self, atom: &Atom) -> Option<hid::catalog::Page<'_>> {
    self.catalog.page(atom)
  }
}

#[cfg(test)]
mod tests {
  use tree_sitter::Parser;

  use super::{Analysis, DiagnosticCode};

  #[test]
  fn source_map_marks_both_occurrences_after_a_recovered_field_is_skipped() {
    let text = "application 1: Gamepad { input { #[bits(1), logical(0..=1)] variable 9: ; #[bits(1), bits(2), logical(0..=1)] variable 9: 2; } }";
    let tree = tree(text);
    assert!(tree.root_node().has_error());

    let analysis = Analysis::new(text, &tree);
    let duplicate = analysis.diagnostics.iter().find(|d| d.code == DiagnosticCode::DuplicateFieldProperty).unwrap();
    assert_eq!(&text[duplicate.span.clone()], "bits(2)");

    let first = duplicate.related.clone().unwrap();
    assert_eq!(first.start, text.find("bits(1), bits(2)").unwrap());
    assert_eq!(&text[first], "bits(1)");
  }

  #[test]
  fn hints_distinguish_implicit_padding_from_required_padding() {
    let text = r#"
    application 1: Gamepad {
      #[id(1)] input {
        #[bits(1), logical(0..=1), pad_to(8)] variable 9: 1;
      }
      #[id(2), no_padding] input { #[bits(1), logical(0..=1), pad_to(8)] variable 9: 1; }
    }
  "#;

    let analysis = parse(text);
    assert!(analysis.diagnostics.is_empty(), "{:?}", analysis.diagnostics);

    let attributes: Vec<_> = analysis.hints.iter().map(|hint| &text[hint.span.clone()]).collect();
    assert_eq!(attributes, ["pad_to(8)"]);
    assert_eq!(analysis.hints[0].span.start, text.find("pad_to(8)").unwrap());
  }

  #[test]
  fn buffered_bytes_cannot_start_after_a_partial_byte() {
    let source = r#"
    application 1: Gamepad {
      input {
        #[bits(1), logical(0..=1)] variable 9: 1;
        #[bits(8), logical(0..=255), buffered_bytes] variable 1: X;
      }
    }
  "#;
    let diagnostics = super::parse(source).unwrap_err();

    assert!(diagnostics.iter().any(|d| d.code == DiagnosticCode::BufferedBytesOffset));
  }

  fn tree(text: &str) -> tree_sitter::Tree {
    let mut parser = Parser::new();

    parser.set_language(&crate::language()).unwrap();
    parser.parse(text, None).unwrap()
  }

  fn parse(text: &str) -> Analysis {
    let tree = tree(text);
    assert!(!tree.root_node().has_error(), "{}", tree.root_node().to_sexp());

    Analysis::new(text, &tree)
  }

  #[test]
  fn exact_value_checks_width_but_not_hid_state() {
    let text = "exact { report_id: u8 = 0; usage_page: u16 = 65535; output: u8 = 0x1_00; }";
    let analysis = parse(text);

    let diagnostics = &analysis.diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code, DiagnosticCode::ExactValueOverflow);
    assert_eq!(&text[diagnostics[0].span.clone()], "0x1_00");
  }

  #[test]
  fn custom_usage_resolves_only_in_its_document() {
    let application = r#"
    application "generic\u{20}desktop": Mouse {
      input { #[bits(8), logical(0..=255)] variable "vendor 🐁": 0x02; }
    }
  "#;

    let declarations = r##"
    #[id(0b_1111_1111_0000_0000)]
    usage_page r#"Vendor 🐁"# { #[kinds(DV), id(2)] usage Dial; }
  "##;

    let text = format!("{declarations}{application}");

    let analysis = parse(&text);

    assert!(analysis.diagnostics.is_empty(), "{:?}", analysis.diagnostics);

    let diagnostics = parse(application).diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code, DiagnosticCode::UnknownPage);
    assert_eq!(&application[diagnostics[0].span.clone()], "\"vendor 🐁\"");
  }

  #[test]
  fn unaligned_report_points_to_its_final_padding_policy() {
    let text = r#"
    application "Generic Desktop": Mouse {
      #[id(1), no_padding]
      input { #[bits(3), logical(0..=1)] variable Button: 1; }
      #[id(1)]
      input {
        #[no_padding]
        physical { #[bits(2), logical(0..=1)] variable Button: 2; }
      }
    }
  "#;

    let diagnostics = parse(text).diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.code, DiagnosticCode::UnalignedReport);
    assert_eq!(diagnostic.span.start, text.rfind("no_padding").unwrap());
    assert!(diagnostic.message.contains("5 payload bits"));
    assert!(text[diagnostic.related.clone().unwrap()].contains("Button: 2"));
  }
}
