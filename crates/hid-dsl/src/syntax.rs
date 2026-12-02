use tree_sitter::Node;

use crate::{Diagnostic, DiagnosticCode};

pub fn errors(root: Node<'_>, limit: usize) -> Vec<Diagnostic> {
  let mut out = Vec::<Diagnostic>::new();

  let mut cursor = root.walk();

  loop {
    let node = cursor.node();

    if node.is_error() || node.is_missing() {
      let span = node.byte_range();

      if !out.last().is_some_and(|previous| previous.span == span) {
        let (code, message) = if node.is_missing() {
          (DiagnosticCode::SyntaxMissing, format!("expected `{}`", node.kind()))
        } else {
          (DiagnosticCode::SyntaxError, "unexpected syntax".into())
        };

        out.push(Diagnostic {
          code,
          span,
          message,
          related: None,
        });

        if out.len() >= limit {
          break;
        }
      }
    } else if node.has_error() && cursor.goto_first_child() {
      continue;
    }

    while !cursor.goto_next_sibling() {
      if !cursor.goto_parent() {
        return out;
      }
    }
  }

  out
}
