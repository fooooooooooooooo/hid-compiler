//! extract usage descriptions from `pdftotext -layout` output for pinned HUT 1.7 PDF
//!
//! use the attachment for page and usage identities and rendered tables for section references
//! extract definitions only from typed rows or sections named for individual usages

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use hid::generated::{USAGE_PAGES, UsageKind, UsagePage};

use super::Descriptions;

pub fn extract(layout: &str) -> Result<Descriptions> {
  extract_pages(layout, USAGE_PAGES)
}

fn extract_pages(layout: &str, pages: &[UsagePage]) -> Result<Descriptions> {
  let chapters = chapters(layout);

  let mut descriptions = Descriptions::default();

  for page in pages {
    let chapter = chapters.get(&page.id).with_context(|| {
      format!("no HUT 1.7 chapter for `{}` (`0x{:04X}`) in `pdftotext -layout` output", page.name, page.id)
    })?;

    let header = chapter.lines.iter().position(|line| table_header(line)).context("missing HUT usage table header")?;

    let caption_prefix = format!("Table {}.", chapter.number);

    let tail = &chapter.lines[header + 1..];

    let (end, reference) =
      if let Some(end) = tail.iter().position(|line| line.trim_start().starts_with(&caption_prefix)) {
        (end, tail[end].trim().to_owned())
      } else if page.id == 0x07 {
        // footnotes follow uncaptioned Keyboard/Keypad usage table
        let end = tail
          .iter()
          .rposition(|line| table_header(line))
          .and_then(|last_header| {
            tail[last_header..]
              .iter()
              .position(|line| line.split_whitespace().eq(["E8-FFFF", "Reserved"]))
              .map(|offset| last_header + offset)
          })
          .context("missing end of HUT Keyboard/Keypad usage table")?;

        (end, format!("§{} {}", chapter.number, chapter.title))
      } else {
        anyhow::bail!("missing HUT usage table caption for `{}`", page.name);
      };

    if page.generator.is_some() {
      let intro = prose(chapter.lines[..header].iter().copied());
      ensure!(!intro.is_empty(), "missing HUT family description for `{}`", page.name);
      let heading = chapter.title;

      descriptions.families.insert(page.id, format!("HUT 1.7 §{} {heading}\n\n{intro}", chapter.number));
    }

    if page.usages.is_empty() {
      continue;
    }

    let (sections, definitions) = definition_sections(chapter);

    let has_section_column = chapter.lines[header].trim_end().ends_with("Section");

    let notes = if page.id == 0x07 { keyboard_notes(&tail[end + 1..]) } else { Vec::new() };

    let mut rows = BTreeMap::new();

    for line in &tail[..end] {
      if let Some((id, row)) = usage_row(line, has_section_column, chapter.number) {
        rows.entry(id).or_insert_with(Vec::new).push(row);
      }
    }

    ensure!(!rows.is_empty(), "no typed HUT usage table rows for `{}`", page.name);

    for usage in page.usages {
      let name = name_key(usage.name);

      let row = rows.get(&usage.id).and_then(|rows| match rows.as_slice() {
        [row] => Some(row),
        _ => {
          let mut matching = rows.iter().filter(|row| name_key(row.name) == name);

          let row = matching.next()?;
          matching.next().is_none().then_some(row)
        },
      });

      let section = row.and_then(|row| row.section);

      let text = row.and_then(|row| {
        let section = row.section?;
        // require the normalized name to match so a shared numeric ID cannot misattribute prose
        if name == name_key(row.name) {
          best_definition(&definitions, section, definition_name(&name, page.id, usage.id), usage.kinds)
        } else {
          None
        }
      });

      let text = text.map(str::to_owned).unwrap_or_else(|| {
        if let Some(number) = section {
          let heading = sections.get(number).map(|title| format!(" {title}")).unwrap_or_default();

          format!("HUT 1.7 §{number}{heading}\n\nno individual definition extracted")
        } else if let Some(row) = row {
          if let Some(notes) = usage_notes(&notes, row.name, usage.name) {
            format!("HUT 1.7 {reference}\n\n{notes}")
          } else {
            format!("HUT 1.7 {reference}\n\nno individual definition extracted")
          }
        } else {
          format!("HUT 1.7 {reference}\n\nno matching usage row in PDF table")
        }
      });

      let key = (u32::from(page.id) << 16) | u32::from(usage.id);

      descriptions.usages.insert(key, text);
    }
  }

  Ok(descriptions)
}

struct Chapter<'a> {
  number: &'a str,
  title: &'a str,
  lines: Vec<&'a str>,
}

fn chapters(layout: &str) -> BTreeMap<u16, Chapter<'_>> {
  let mut result = BTreeMap::new();

  let mut current = None;

  for page in layout.split('\x0c') {
    let lines: Vec<_> = page.lines().collect();

    let Some(start) = lines.iter().position(|line| !line.trim().is_empty()) else {
      continue;
    };

    let end = lines.iter().rposition(|line| !line.trim().is_empty()).unwrap();

    // skip blank lines before Poppler footer because rows or paragraphs can span pages
    let footer = end > start && lines[end - 1].trim().is_empty() && lines[end].trim().parse::<u16>().is_ok();

    let end = if footer {
      lines[..end].iter().rposition(|line| !line.trim().is_empty()).unwrap() + 1
    } else {
      end + 1
    };

    let mut lines = &lines[start..end];

    // only check page start since cross references can look like headings
    if let Some((id, number, title)) = chapter_heading(lines[0]) {
      result.insert(id, Chapter {
        number,
        title,
        lines: Vec::new(),
      });

      current = Some(id);

      lines = &lines[1..];
    }

    if let Some(chapter) = current.and_then(|id| result.get_mut(&id)) {
      chapter.lines.extend_from_slice(lines);
    }
  }

  result
}

fn chapter_heading(line: &str) -> Option<(u16, &str, &str)> {
  let (number, title) = line.split_once(' ')?;
  number.parse::<u8>().ok()?;
  let title = title.trim();
  let (_, hex) = title.rsplit_once(" Page (0x")?;
  let id = u16::from_str_radix(hex.strip_suffix(')')?, 16).ok()?;
  Some((id, number, title))
}

fn section_heading<'a>(line: &'a str, chapter: &str) -> Option<(&'a str, &'a str)> {
  let (number, title) = line.split_once("  ")?;

  if number.split_once('.')?.0 != chapter || !section_number(number) {
    return None;
  }

  Some((number, title.trim()))
}

fn section_number(s: &str) -> bool {
  s.contains('.') && s.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn table_header(line: &str) -> bool {
  let mut words = line.split_whitespace();
  words.by_ref().take(5).eq(["Usage", "ID", "Usage", "Name", "Usage"]) && matches!(words.next(), Some("Type" | "Types"))
}

struct UsageRow<'a> {
  name: &'a str,
  section: Option<&'a str>,
}

fn usage_row<'a>(line: &'a str, has_section: bool, chapter: &str) -> Option<(u16, UsageRow<'a>)> {
  let (id, rest) = line.trim_start().split_once(' ')?;

  if !(2..=4).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
    return None;
  }

  let id = u16::from_str_radix(id, 16).ok()?;

  let mut cells = cells(rest);

  let (_, name) = cells.next()?;

  // skip untyped `Undefined` and `Reserved` rows without dropping typed usages
  // such as `Sensor State: Undefined`
  if !cells.next()?.1.split('/').all(|kind| usage_kind(kind.trim()).is_some()) {
    return None;
  }

  let section = if has_section {
    cells
      .next()
      .map(|(_, text)| text)
      .filter(|s| section_number(s) && s.split_once('.').is_some_and(|(head, _)| head == chapter))
  } else {
    None
  };

  Some((id, UsageRow { name, section }))
}

// count characters rather than bytes so wrapped cells align with non-ASCII text
fn cells(mut line: &str) -> impl Iterator<Item = (usize, &str)> {
  let mut offset = 0;

  std::iter::from_fn(move || {
    let trimmed = line.trim_start_matches(' ');
    offset += line.len() - trimmed.len();

    if trimmed.is_empty() {
      return None;
    }

    let (cell, remaining) = trimmed.split_once("  ").unwrap_or((trimmed, ""));

    let column = offset;
    offset += cell.chars().count() + 2;

    line = remaining;

    Some((column, cell.trim_end()))
  })
}

fn name_key(name: &str) -> String {
  // strip trailing HUT Review Request references but keep punctuation in names
  // such as `+10` and `+100`
  let name = name.trim();

  let name = name
    .rsplit_once(" [")
    .filter(|(_, suffix)| {
      suffix.strip_suffix(']').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
    .map_or(name, |(name, _)| name);

  name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn definition_name(name: &str, page: u16, id: u16) -> &str {
  // limit HUT 1.7 spelling aliases to the matching usage ID and page
  match (page, id, name) {
    (0x0C, 0x00A1, "once") => "once 1",
    (0x0C, 0x00D8, "start or stop voice dictation session") => "start/stop voice dictation session",
    (0x0C, 0x029B, "ac disribute horizontally") => "ac distribute horizontally",
    (0x0C, 0x0511, "contact email main") => "contact email id",
    (0xF1D0, 0x0020, "input report data") => "input data report",
    (0xF1D0, 0x0021, "output report data") => "output data report",
    _ => name,
  }
}

fn keyboard_notes(lines: &[&str]) -> Vec<Prose> {
  let mut notes = Vec::<Prose>::new();

  for line in lines {
    if line.starts_with("Note ") {
      // international keyboard mapping table is separate from usage notes
      break;
    }

    if line.starts_with(' ')
      && let Some((number, text)) = line.trim_start().split_once(' ')
      && number.parse::<usize>() == Ok(notes.len() + 1)
    {
      let mut note = Prose::default();
      note.push(text);
      notes.push(note);
    } else if let Some(note) = notes.last_mut() {
      note.push(line);
    }
  }

  notes
}

fn usage_notes(notes: &[Prose], printed: &str, canonical: &str) -> Option<String> {
  if notes.is_empty() {
    return None;
  }

  let printed = name_key(printed);
  let canonical = name_key(canonical);

  if printed == canonical {
    // digits in names like `Keyboard F1` are not note numbers
    return None;
  }

  // match digits in usage name before reading note numbers such as `24` after
  // `Keyboard LANG1` and fall back to trailing digits for spelling variants
  let suffix_start = printed.trim_end_matches(|c: char| c.is_ascii_digit() || c == ',').len();
  let suffix = printed.strip_prefix(&canonical).unwrap_or(&printed[suffix_start..]);

  let text = suffix
    .split(',')
    .filter_map(|number| {
      let number = number.trim();

      if number.starts_with('0') {
        return None;
      }

      let index = number.parse::<usize>().ok()?.checked_sub(1)?;

      let note = &notes.get(index)?.text;
      (!note.is_empty() && note != "See additional footnotes below").then(|| format!("table note {number}: {note}"))
    })
    .collect::<Vec<_>>()
    .join("\n\n");

  (!text.is_empty()).then_some(text)
}

#[derive(Default)]
struct Prose {
  text: String,
  new_paragraph: bool,
}

impl Prose {
  fn push(&mut self, line: &str) {
    let line = line.trim();

    if line.is_empty() {
      self.new_paragraph = true;
      return;
    }

    if !self.text.is_empty() {
      self.text.push_str(if self.new_paragraph {
        "\n\n"
      } else if line.starts_with('•') {
        "\n"
      } else {
        " "
      });
    }

    for (index, word) in line.split_whitespace().enumerate() {
      if index != 0 {
        self.text.push(' ');
      }

      self.text.extend(word.chars().filter(|c| !c.is_control()));
    }

    self.new_paragraph = false;
  }
}

fn prose<'a>(lines: impl IntoIterator<Item = &'a str>) -> String {
  let mut result = Prose::default();

  for line in lines {
    result.push(line);
  }
  result.text
}

struct Definition<'a> {
  section: &'a str,
  name: String,
  kinds: Vec<UsageKind>,
  text: String,
}

fn best_definition<'a>(
  definitions: &'a [Definition<'_>],
  section: &str,
  name: &str,
  kinds: &[UsageKind],
) -> Option<&'a str> {
  // prefer typed definitions even in child sections because matching headings
  // may only introduce the usage
  let mut candidates = [None; 4];

  for definition in definitions
    .iter()
    .filter(|d| d.name == name && (d.kinds.is_empty() || d.kinds.iter().any(|kind| kinds.contains(kind))))
  {
    let distance = if definition.section == section {
      0
    } else if definition.section.strip_prefix(section).is_some_and(|tail| tail.starts_with('.')) {
      1
    } else {
      continue;
    };

    let slot = &mut candidates[distance + if definition.kinds.is_empty() { 2 } else { 0 }];

    // treat different definitions at equal rank as ambiguous rather than using PDF order
    *slot = match *slot {
      None => Some(Some(definition.text.as_str())),
      Some(Some(text)) if text == definition.text => *slot,
      Some(_) => Some(None),
    };
  }

  candidates.into_iter().find_map(|rank| rank).flatten()
}

fn usage_kind(token: &str) -> Option<UsageKind> {
  use UsageKind::*;

  Some(match token {
    "LC" => Lc,
    "OOC" => Ooc,
    "MC" => Mc,
    "OSC" => Osc,
    "RTC" => Rtc,
    "Sel" => Sel,
    "SV" => Sv,
    "SF" => Sf,
    "DV" => Dv,
    "DF" => Df,
    "Buffered Bytes" => BufferedBytes,
    "NAry" | "Nary" => Nary,
    "CA" => Ca,
    "CL" => Cl,
    "CP" => Cp,
    "US" => Us,
    "UM" => Um,
    _ => return None,
  })
}

fn definition_header(line: &str) -> bool {
  let columns: Vec<_> = cells(line).map(|(_, text)| text).collect();

  matches!(columns.as_slice(), ["Usage Name", "Usage Type" | "Usage Types", "Description"])
}

struct DefinitionRow<'a> {
  name_column: usize,
  type_column: usize,
  name: &'a str,
  kinds: Vec<UsageKind>,
  description: Option<(usize, &'a str)>,
}

fn definition_row(line: &str) -> Option<DefinitionRow<'_>> {
  let mut columns = cells(line);

  let (name_column, name) = columns.next()?;
  let (type_column, kinds) = columns.next()?;

  let kinds = kinds.split('/').map(str::trim).map(usage_kind).collect::<Option<Vec<_>>>()?;
  let description = columns.next().map(|(column, _)| (column, column_suffix(line, column)));

  Some(DefinitionRow {
    name_column,
    type_column,
    name,
    kinds,
    description,
  })
}

fn column_suffix(line: &str, column: usize) -> &str {
  // keep full description column since justified prose can contain gaps
  &line[line.char_indices().nth(column).map_or(line.len(), |(byte, _)| byte)..]
}

fn definition_sections<'a>(chapter: &Chapter<'a>) -> (BTreeMap<&'a str, &'a str>, Vec<Definition<'a>>) {
  let mut sections = BTreeMap::new();
  let mut definitions = Vec::new();

  let mut section = chapter.number;

  let mut lines = chapter.lines.iter().copied().peekable();

  while let Some(line) = lines.next() {
    if let Some((number, title)) = section_heading(line, chapter.number) {
      section = number;
      sections.insert(number, title);

      // use only the lead paragraph to avoid borrowing prose from neighboring sections
      let mut leading = lines.clone().skip_while(|line| line.trim().is_empty()).peekable();

      if leading.peek().is_some_and(|line| {
        line.starts_with(char::is_alphabetic)
          && !definition_header(line)
          && !table_header(line)
          && section_heading(line, chapter.number).is_none()
      }) {
        let text = prose(leading.take_while(|line| {
          !line.trim().is_empty()
            && !definition_header(line)
            && !table_header(line)
            && section_heading(line, chapter.number).is_none()
        }));

        if !text.is_empty() {
          definitions.push(Definition {
            section,
            name: name_key(title),
            kinds: Vec::new(),
            text,
          });
        }
      }

      continue;
    }

    if !definition_header(line) {
      continue;
    }

    let Some((header_column, _)) = cells(line).nth(2) else {
      continue;
    };

    while let Some(mut row) = lines.peek().and_then(|line| definition_row(line)) {
      lines.next();
      let mut name = row.name.to_owned();
      let (description_column, first) = row.description.unwrap_or((header_column, ""));

      let mut content = Prose::default();
      let mut list_column = None;

      content.push(first);

      while let Some(&line) = lines.peek() {
        if line.trim().is_empty() {
          content.push(line);
        } else if definition_header(line)
          || section_heading(line, chapter.number).is_some()
          || definition_row(line).is_some()
          || line.trim_start().starts_with("Table ")
          || line.trim_start().starts_with("Figure ")
        {
          break;
        } else {
          let was_list = list_column.is_some();

          match continuation(line, &row, description_column, &mut list_column) {
            Some(Continuation::Name(fragment)) => {
              name.push(' ');
              name.push_str(fragment);
            },
            Some(Continuation::Text(label, text)) => {
              if let Some(label) = label {
                name.push(' ');
                name.push_str(label);
              }

              if was_list && list_column.is_none() {
                content.push("");
              }

              content.push(text);
            },
            Some(Continuation::Variant(kind, label, text)) => {
              if !row.kinds.contains(&kind) {
                row.kinds.push(kind);
              }

              content.push("");
              content.push(&format!("{label}: {text}"));
            },

            None => break,
          }
        }

        lines.next();
      }

      if !content.text.is_empty() {
        definitions.push(Definition {
          section,
          name: name_key(&name),
          kinds: row.kinds,
          text: content.text,
        });
      }
    }
  }

  (sections, definitions)
}

enum Continuation<'a> {
  Name(&'a str),
  Text(Option<&'a str>, &'a str),
  Variant(UsageKind, &'a str, &'a str),
}

fn continuation<'a>(
  line: &'a str,
  row: &DefinitionRow<'_>,
  description_column: usize,
  list_column: &mut Option<usize>,
) -> Option<Continuation<'a>> {
  let mut cells = cells(line);

  let (first_column, first) = cells.next()?;

  if first_column.abs_diff(row.type_column) <= 1
    && let Some(kind) = usage_kind(first)
    && let Some((column, _)) = cells.next()
    && column.abs_diff(description_column) <= 1
  {
    *list_column = None;
    return Some(Continuation::Variant(kind, first, column_suffix(line, column)));
  }

  let (label, description) =
    if first_column.abs_diff(row.name_column) <= 1 && first_column + first.chars().count() <= row.type_column {
      (Some(first), cells.next())
    } else {
      (None, Some((first_column, first)))
    };

  let Some((column, text)) = description else {
    return label.map(Continuation::Name);
  };

  if text.starts_with('•') && column + 1 >= description_column {
    *list_column = Some(column + 2);
  } else if column.abs_diff(description_column) <= 1 {
    *list_column = None;
  } else if !list_column.is_some_and(|column_after_bullet| column.abs_diff(column_after_bullet) <= 1) {
    return None;
  }

  Some(Continuation::Text(label, column_suffix(line, column)))
}

#[cfg(test)]
mod tests {
  use hid::generated::{Usage, UsageGenerator, UsageKind};

  use super::*;

  const TEST_PAGE: UsagePage = UsagePage {
    id: 0x01,
    name: "Generic Desktop",
    generator: None,
    usages: &[
      Usage {
        page_id: 1,
        id: 1,
        name: "Wrapped Name",
        kinds: &[UsageKind::Dv],
      },
      Usage {
        page_id: 1,
        id: 2,
        name: "Other",
        kinds: &[UsageKind::Dv],
      },
    ],
  };

  #[test]
  fn binds_wrapped_definition_rows_across_pages_without_swallowing_neighbors() {
    let layout = concat!(
      "4   Generic Desktop Page (0x01)                         32\n\x0c",
      "4   Generic Desktop Page (0x01)\n",
      "    Usage ID  Usage Name    Usage Types  Section\n",
      "    01        Wrapped Name  DV           4.1\n",
      "    02        Other         DV           4.1\n",
      "    03-FFFF   Reserved\n",
      "         Table 4.1: Generic Desktop Page\n\n        32\n\x0c",
      "4.1   Values\n\n",
      "Page context is not a description of any single usage.\n\n",
      "Usage Name  Usage Type  Description\n",
      "Wrapped     DV          Measures displacement in one direction,\n",
      "Name                    even with signed reports.\n\n",
      "                        An optional second paragraph.\n\n        33\n\x0c",
      "                        This paragraph continues across the page.\n",
      "Other       DV\n\n        34\n\x0c",
    );

    let descriptions = extract_pages(layout, &[TEST_PAGE]).unwrap();

    assert_eq!(
      descriptions.usages[&0x0001_0001],
      "Measures displacement in one direction, even with signed reports.\n\nAn optional second paragraph. This paragraph continues across the page."
    );
    assert_eq!(descriptions.usages[&0x0001_0002], "HUT 1.7 §4.1 Values\n\nno individual definition extracted");
  }

  #[test]
  fn describes_generated_family_without_inventing_an_explicit_row_for_every_id() {
    let page = UsagePage {
      id: 0x0A,
      name: "Ordinal",
      usages: &[],
      generator: Some(UsageGenerator {
        name_prefix: "Instance",
        start_id: 1,
        end_id: 65535,
        kinds: &[UsageKind::Um],
      }),
    };

    let layout = "\x0c13 Ordinal Page (0x0A)\nUse ordinal IDs to distinguish instances.\nA second line of context.\n\nInstances need not be similar.\n\n   Usage ID Usage Name Usage Type\n   01       Instance 1 UM\n   FFFF     Instance 65535 UM\n           Table 13.1: Ordinal Page\n\n    111\n\x0c";

    let descriptions = extract_pages(layout, &[page]).unwrap();

    assert!(descriptions.usages.is_empty());
    assert_eq!(
      descriptions.families[&0x0A],
      "HUT 1.7 §13 Ordinal Page (0x0A)\n\nUse ordinal IDs to distinguish instances. A second line of context.\n\nInstances need not be similar."
    );
  }

  #[test]
  fn keyboard_footnotes_are_context_and_not_digits_in_the_name() {
    use hid::generated::keyboard_keypad::{KEYBOARD_F1, KEYBOARD_LANG1};

    let page = UsagePage {
      usages: &[KEYBOARD_F1, KEYBOARD_LANG1],
      ..hid::generated::keyboard_keypad::PAGE
    };

    let layout = concat!(
      "10 Keyboard/Keypad Page (0x07)\n",
      "Usage ID  Usage Name       Usage Type  Boot\n",
      "3A        Keyboard F1      Sel         Yes\n\n       89\n\x0c",
      "Usage ID  Usage Name       Usage Type  Boot\n",
      "90        Keyboard LANG11  Sel         Yes\n",
      "E8-FFFF   Reserved\n\n       90\n\x0c",
      "  1 Context for this language key,\n",
      "not a separate definition.\n",
      "  2 Unrelated note.\n\n       91\n\x0c",
      "Note     AT-104      DOS/V-109 (suggested)\n",
      "  1      Nothing else.\n\n       92\n\x0c",
    );

    let descriptions = extract_pages(layout, &[page]).unwrap();

    assert_eq!(
      descriptions.usages[&0x0007_0090],
      "HUT 1.7 §10 Keyboard/Keypad Page (0x07)\n\ntable note 1: Context for this language key, not a separate definition."
    );
    assert!(!descriptions.usages[&0x0007_003A].contains("table note"));
  }
}
