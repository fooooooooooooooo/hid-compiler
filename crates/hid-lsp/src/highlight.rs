use std::ops::Range;

use lsp_types::{
  SemanticToken, SemanticTokenType, SemanticTokens, SemanticTokensFullOptions, SemanticTokensLegend,
  SemanticTokensOptions, SemanticTokensServerCapabilities,
};
use tree_sitter::{Node, Query, QueryCursor, StreamingIterator};

use crate::positions::Lines;

const MAX_TOKENS: usize = 20_000;
const QUERY: &str = include_str!("semantic-tokens.scm");
const TYPES: &[SemanticTokenType] = &[
  SemanticTokenType::KEYWORD,
  SemanticTokenType::COMMENT,
  SemanticTokenType::STRING,
  SemanticTokenType::NUMBER,
  SemanticTokenType::TYPE,
  SemanticTokenType::PROPERTY,
  SemanticTokenType::FUNCTION,
  SemanticTokenType::ENUM_MEMBER,
  SemanticTokenType::DECORATOR,
  SemanticTokenType::OPERATOR,
];

pub struct Highlighter {
  query: Query,
  types: Vec<Option<u32>>,
}

impl Highlighter {
  pub fn new() -> Result<Self, tree_sitter::QueryError> {
    let query = Query::new(&hid_dsl::language(), QUERY)?;

    let types: Vec<_> = query
      .capture_names()
      .iter()
      .map(|name| match *name {
        "keyword" => Some(0),
        "comment" => Some(1),
        "string" => Some(2),
        "number" => Some(3),
        "type" | "type.builtin" => Some(4),
        "property" => Some(5),
        "function.builtin" => Some(6),
        "constant" => Some(7),
        "attribute" => Some(8),
        "operator" => Some(9),
        _ => None,
      })
      .collect();

    Ok(Self { query, types })
  }

  pub fn capabilities() -> SemanticTokensServerCapabilities {
    SemanticTokensServerCapabilities::SemanticTokensOptions(SemanticTokensOptions {
      legend: SemanticTokensLegend {
        token_types: TYPES.to_vec(),
        token_modifiers: Vec::new(),
      },
      full: Some(SemanticTokensFullOptions::Bool(true)),
      ..SemanticTokensOptions::default()
    })
  }

  pub fn tokens<'a>(
    &self,
    text: &str,
    lines: &Lines,
    regions: impl Iterator<Item = (Range<usize>, Node<'a>)>,
  ) -> SemanticTokens {
    let mut output = Tokens::default();
    let mut cursor = QueryCursor::new();

    for (region, root) in regions {
      let mut captures = cursor.captures(&self.query, root, text[region.clone()].as_bytes());

      let mut previous: Option<(Range<usize>, u32)> = None;

      while let Some((matched, index)) = captures.next() {
        let capture = matched.captures[*index];

        let Some(kind) = self.types[capture.index as usize] else {
          continue;
        };

        let local = capture.node.byte_range();

        if local.is_empty() || local.end > region.len() {
          continue;
        }

        let span = region.start + local.start..region.start + local.end;

        if let Some((old, old_kind)) = previous.as_mut() {
          if *old == span {
            // named captures override coincident keyword captures
            *old_kind = (*old_kind).max(kind);

            continue;
          }

          if old.end > span.start {
            continue;
          }

          output.push(text, lines, old.clone(), *old_kind);

          if output.data.len() == MAX_TOKENS {
            return output.finish();
          }
        }

        previous = Some((span, kind));
      }

      if let Some((span, kind)) = previous {
        output.push(text, lines, span, kind);

        if output.data.len() == MAX_TOKENS {
          break;
        }
      }
    }

    output.finish()
  }
}

#[derive(Default)]
struct Tokens {
  data: Vec<SemanticToken>,
  last_line: u32,
  last_offset: usize,
}

impl Tokens {
  fn push(&mut self, text: &str, lines: &Lines, span: Range<usize>, kind: u32) {
    let limit = MAX_TOKENS - self.data.len();
    for (line, line_start, part) in lines.segments(text, span).take(limit) {
      let line = line as u32;

      let delta_line = line - self.last_line;

      let origin = if delta_line == 0 { self.last_offset } else { line_start };

      let delta_start = text[origin..part.start].encode_utf16().count() as u32;

      self.data.push(SemanticToken {
        delta_line,
        delta_start,
        length: text[part.clone()].encode_utf16().count() as u32,
        token_type: kind,
        token_modifiers_bitset: 0,
      });

      self.last_offset = part.start;

      self.last_line = line;
    }
  }

  fn finish(self) -> SemanticTokens {
    SemanticTokens {
      result_id: None,
      data: self.data,
    }
  }
}
