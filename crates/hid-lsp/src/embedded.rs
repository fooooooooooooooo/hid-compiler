use std::ops::Range;

use tree_sitter::{Node, Tree};

#[derive(Clone, Copy)]
pub enum Grammar {
  Hid,
}

const TARGETS: &[(&str, Grammar)] = &[("hid_descriptor", Grammar::Hid)];

pub struct Body {
  pub span: Range<usize>,
  pub grammar: Grammar,
}

pub fn bodies(tree: &Tree, text: &str) -> Vec<Body> {
  let mut cursor = tree.walk();

  let mut bodies = Vec::new();

  loop {
    let node = cursor.node();

    match node.kind() {
      "macro_invocation" => {
        if let Some(body) = body(node, text) {
          bodies.push(body);
        }
      },
      "token_tree" | "macro_definition" => {},
      _ if cursor.goto_first_child() => continue,
      _ => {},
    }

    while !cursor.goto_next_sibling() {
      if !cursor.goto_parent() {
        return bodies;
      }
    }
  }
}

fn body(invocation: Node<'_>, text: &str) -> Option<Body> {
  let path = invocation.child_by_field_name("macro")?;
  let name = if path.kind() == "scoped_identifier" { path.child_by_field_name("name")? } else { path };

  let name = text.get(name.byte_range())?;

  let &(_, grammar) = TARGETS.iter().find(|(target, _)| *target == name)?;

  let token_tree = invocation.named_children(&mut invocation.walk()).find(|child| child.kind() == "token_tree")?;

  let open = token_tree.child(0)?;
  let close = token_tree.child(token_tree.child_count().checked_sub(1)? as u32)?;

  let expected = match open.kind() {
    "(" => ")",
    "[" => "]",
    "{" => "}",
    _ => return None,
  };

  if open.is_missing() || close.kind() != expected || close.start_byte() < open.end_byte() {
    return None;
  }

  // accept missing closing delimiter only when recovery preserves outer token tree
  Some(Body {
    span: open.end_byte()..close.start_byte(),
    grammar,
  })
}
