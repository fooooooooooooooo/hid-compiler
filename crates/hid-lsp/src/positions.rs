use lsp_types::{Position, Range};

pub struct Lines(Vec<usize>);

impl Lines {
  pub fn new(text: &str) -> Self {
    let bytes = text.as_bytes();

    let breaks = bytes.iter().enumerate().filter_map(|(i, &byte)| match byte {
      b'\n' => Some(i + 1),
      b'\r' if bytes.get(i + 1) != Some(&b'\n') => Some(i + 1),
      _ => None,
    });

    Self(std::iter::once(0).chain(breaks).collect())
  }

  fn line_end(&self, text: &str, line: usize) -> usize {
    let Some(&next) = self.0.get(line + 1) else {
      return text.len();
    };

    if text[..next].ends_with("\r\n") { next - 2 } else { next - 1 }
  }

  pub fn position(&self, text: &str, offset: usize) -> Option<Position> {
    if !text.is_char_boundary(offset) {
      return None;
    }

    let line = self.0.partition_point(|&start| start <= offset) - 1;

    if offset > self.line_end(text, line) {
      return None;
    }

    let units = text[self.0[line]..offset].encode_utf16().count();

    Some(Position::new(line.try_into().ok()?, units.try_into().ok()?))
  }

  pub fn offset(&self, text: &str, position: Position) -> Option<usize> {
    let line = position.line as usize;

    let start = *self.0.get(line)?;
    let end = self.line_end(text, line);
    let mut units = position.character as usize;
    for (byte, ch) in text[start..end].char_indices() {
      if units == 0 {
        return Some(start + byte);
      }

      units = units.checked_sub(ch.len_utf16())?;
    }

    (units == 0).then_some(end)
  }

  pub fn segments<'a>(
    &'a self,
    text: &'a str,
    span: std::ops::Range<usize>,
  ) -> impl Iterator<Item = (usize, usize, std::ops::Range<usize>)> + 'a {
    let first = self.0.partition_point(|&start| start <= span.start) - 1;

    self
      .0
      .iter()
      .copied()
      .enumerate()
      .skip(first)
      .take_while(move |&(_, start)| start < span.end)
      .filter_map(move |(line, start)| {
        let part = start.max(span.start)..self.line_end(text, line).min(span.end);
        (!part.is_empty()).then_some((line, start, part))
      })
  }

  pub fn range(&self, text: &str, span: std::ops::Range<usize>) -> Option<Range> {
    Some(Range::new(self.position(text, span.start)?, self.position(text, span.end)?))
  }
}
