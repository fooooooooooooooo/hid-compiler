use std::ops::Range;

use tree_sitter::Node;

type Span = Range<usize>;

const WINDOW: usize = 8 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  Word,
  Quoted,
  Punctuation,
  Comment { closed: bool },
}

pub struct Token<'a> {
  pub text: &'a str,
  pub span: Span,
  pub kind: Kind,
}

impl Token<'_> {
  pub fn atom(&self) -> bool {
    matches!(self.kind, Kind::Word | Kind::Quoted)
  }
}

pub fn scan<'a>(text: &'a str, root: Node<'_>, at: usize) -> Option<Vec<Token<'a>>> {
  let mut start = at.saturating_sub(WINDOW);

  while !text.is_char_boundary(start) {
    start += 1;
  }

  let mut end = (at + WINDOW).min(text.len());

  while !text.is_char_boundary(end) {
    end -= 1;
  }

  if let Some(node) = root.descendant_for_byte_range(start, start)
    && matches!(node.kind(), "block_comment" | "raw_string_literal" | "string_literal" | "line_comment")
    && node.start_byte() < start
  {
    if node.end_byte() > at {
      return None;
    }

    start = node.end_byte();
  }

  let mut tokens = Vec::new();

  let mut index = start;

  while index < end {
    let from = index;
    let remaining = &text[from..end];

    let ch = remaining.chars().next()?;

    let (len, kind) = if ch.is_whitespace() || matches!(ch, '\u{200e}' | '\u{200f}') {
      index += ch.len_utf8();

      continue;
    } else if remaining.starts_with("//") {
      let len = remaining.find(['\r', '\n']).unwrap_or(remaining.len());
      (len, Kind::Comment { closed: false })
    } else if remaining.starts_with("/*") {
      let (len, closed) = block_comment(remaining);

      (len, Kind::Comment { closed })
    } else if let Some(hashes) = raw_opener(remaining) {
      let suffix = format!("\"{}", "#".repeat(hashes));

      let body = hashes + 2;

      let len = remaining[body..].find(&suffix).map_or(remaining.len(), |len| body + len + suffix.len());

      (len, Kind::Quoted)
    } else if ch == '"' {
      let complete = root
        .descendant_for_byte_range(from, from + 1)
        .filter(|node| node.kind() == "string_literal" && node.start_byte() == from && node.end_byte() <= end);

      let len = complete.map_or_else(|| ordinary_quote(remaining), |node| node.end_byte() - from);

      (len, Kind::Quoted)
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
      let len = remaining.bytes().take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_').count();

      (len, Kind::Word)
    } else if remaining.starts_with("..=") {
      (3, Kind::Punctuation)
    } else {
      (ch.len_utf8(), Kind::Punctuation)
    };

    index += len;

    if index == end && end < text.len() && from <= at && matches!(kind, Kind::Word | Kind::Quoted) {
      return None;
    }

    tokens.push(Token {
      text: &text[from..index],
      span: from..index,
      kind,
    });
  }

  Some(tokens)
}

pub fn raw_opener(text: &str) -> Option<usize> {
  let after_r = text.strip_prefix('r')?;

  let hashes = after_r.bytes().take_while(|byte| *byte == b'#').count();
  (hashes <= 255 && after_r.as_bytes().get(hashes) == Some(&b'"')).then_some(hashes)
}

fn ordinary_quote(text: &str) -> usize {
  let mut escaped = false;

  for (offset, ch) in text.char_indices().skip(1) {
    match ch {
      '"' if !escaped => return offset + 1,
      '\r' | '\n' if !escaped => return offset,
      _ => {},
    }

    escaped = !escaped && ch == '\\';
  }

  text.len()
}

fn block_comment(text: &str) -> (usize, bool) {
  let mut offset = 2;
  let mut depth = 1usize;

  while let Some(pair) = text.as_bytes().get(offset..offset + 2) {
    match pair {
      b"/*" => {
        depth += 1;
        offset += 2;
      },
      b"*/" => {
        depth -= 1;
        offset += 2;

        if depth == 0 {
          return (offset, true);
        }
      },
      _ => offset += 1,
    }
  }

  (text.len(), false)
}
