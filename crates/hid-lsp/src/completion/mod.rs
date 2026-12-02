use std::collections::HashSet;
use std::ops::Range;

use hid::Atom;
use hid::catalog::{Context, USAGE_KINDS};
use hid::generated::UsageKind;
use hid::model::PropertyKind;
use hid_dsl::{Analysis, parse_atom};
use lsp_types::{CompletionItem, CompletionItemKind, CompletionList, CompletionTextEdit, TextEdit};
use tree_sitter::Node;

use self::context::{EXACT_TAGS, Site, Slot};

mod context;
mod scan;

const MAX_ITEMS: usize = 80;

struct Candidate {
  label: String,
  detail: Option<String>,
  insertion: String,
  kind: CompletionItemKind,
}

pub fn complete(
  text: &str,
  root: Node<'_>,
  analysis: &Analysis,
  at: usize,
  range: impl FnOnce(Range<usize>) -> Option<lsp_types::Range>,
) -> Option<CompletionList> {
  let Site { span, prefix, slot } = context::site(text, root, at)?;

  let range = range(span)?;

  let query = Search::new(prefix)?;

  let sort = matches!(slot, Slot::Page);

  let mut choices = match slot {
    Slot::Page => analysis
      .pages()
      .filter_map(|page| query.catalog(page.name, page.id, &[], CompletionItemKind::CLASS))
      .collect(),
    Slot::Usage(page, context) => usages(analysis, &page, context, &query)?,
    Slot::Attribute(names) => query.words(names, CompletionItemKind::PROPERTY),
    Slot::FieldProperty(kinds) => query.words(kinds.into_iter().map(PropertyKind::name), CompletionItemKind::PROPERTY),
    Slot::Kind(seen) => {
      let names = USAGE_KINDS
        .iter()
        .map(|&(name, _)| name)
        .filter(|name| !seen.iter().any(|old| name.eq_ignore_ascii_case(old)));

      query.words(names, CompletionItemKind::ENUM_MEMBER)
    },
    Slot::ExactTag => query.words(EXACT_TAGS.iter().copied(), CompletionItemKind::PROPERTY),
    Slot::ExactWidth => query.words(["u8", "u16", "u32"], CompletionItemKind::TYPE_PARAMETER),
  };

  if sort {
    choices.sort_by_cached_key(|choice| choice.label.to_lowercase());
  }

  Some(CompletionList {
    is_incomplete: choices.len() > MAX_ITEMS,
    items: choices
      .into_iter()
      .take(MAX_ITEMS)
      .enumerate()
      .map(|(index, candidate)| CompletionItem {
        label: candidate.label,
        kind: Some(candidate.kind),
        detail: candidate.detail,
        filter_text: Some(candidate.insertion.clone()),
        sort_text: Some(format!("{index:03}")),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(range, candidate.insertion))),
        ..CompletionItem::default()
      })
      .collect(),
  })
}

fn usages(analysis: &Analysis, page: &Atom, context: Context, query: &Search) -> Option<Vec<Candidate>> {
  let page = analysis.page(page)?;

  let mut choices: Vec<_> = page
    .usages()
    .filter(|usage| context.allows(usage.kinds))
    .filter_map(|usage| query.catalog(usage.name, usage.id, usage.kinds, CompletionItemKind::ENUM_MEMBER))
    .collect();

  choices.sort_by_cached_key(|choice| choice.label.to_lowercase());

  if let Some(generator) = page.generator()
    && context.allows(generator.kinds)
    && choices.len() <= MAX_ITEMS
  {
    let explicit: HashSet<_> = page.usages().map(|usage| usage.id).collect();

    let generated_query = query.generated_prefix(generator.name_prefix);

    if let Some(generated_query) = generated_query {
      for id in generated_query.matches(generator.start_id, generator.end_id).filter(|id| !explicit.contains(id)) {
        let name = format!("{} {id}", generator.name_prefix);

        if let Some(candidate) = query.catalog(&name, id, generator.kinds, CompletionItemKind::ENUM_MEMBER) {
          choices.push(candidate);

          if choices.len() > MAX_ITEMS {
            break;
          }
        }
      }
    }
  }

  Some(choices)
}

struct Search {
  lower: String,
  quote: Quote,
  numeric: Option<NumberPrefix>,
}

#[derive(Clone, Copy)]
enum Quote {
  Bare,
  Ordinary,
  Raw(usize),
}

impl Search {
  fn new(prefix: &str) -> Option<Self> {
    let (name, quote) = if prefix.starts_with('"') {
      let quoted = match parse_atom(prefix) {
        Some(Atom::Name(name)) => name,
        _ => match parse_atom(&format!("{prefix}\""))? {
          Atom::Name(name) => name,
          Atom::Id(_) => return None,
        },
      };

      (quoted, Quote::Ordinary)
    } else if let Some(hashes) = scan::raw_opener(prefix) {
      let body = &prefix[hashes + 2..];

      let suffix = format!("\"{}", "#".repeat(hashes));

      (body.strip_suffix(&suffix).unwrap_or(body).to_owned(), Quote::Raw(hashes))
    } else {
      (prefix.to_owned(), Quote::Bare)
    };

    let numeric = if matches!(quote, Quote::Bare) && name.starts_with(|ch: char| ch.is_ascii_digit()) {
      Some(NumberPrefix::parse(&name)?)
    } else {
      None
    };

    Some(Self {
      lower: name.to_lowercase(),
      quote,
      numeric,
    })
  }

  fn words<'a>(&self, choices: impl IntoIterator<Item = &'a str>, kind: CompletionItemKind) -> Vec<Candidate> {
    if !matches!(self.quote, Quote::Bare) || self.numeric.is_some() {
      return Vec::new();
    }

    let mut names: Vec<_> = choices.into_iter().filter(|name| name.to_lowercase().starts_with(&self.lower)).collect();

    names.sort_unstable_by_key(|name| name.to_ascii_lowercase());

    names
      .into_iter()
      .map(|name| Candidate {
        label: name.into(),
        detail: None,
        insertion: name.into(),
        kind,
      })
      .collect()
  }

  fn catalog(&self, name: &str, id: u16, kinds: &[UsageKind], kind: CompletionItemKind) -> Option<Candidate> {
    let insertion = if let Some(numeric) = &self.numeric {
      let number = numeric.render(id);
      if !number.trim_start_matches(numeric.marker()).starts_with(&numeric.digits) {
        return None;
      }

      number
    } else {
      if !name.to_lowercase().starts_with(&self.lower) {
        return None;
      }

      match self.quote {
        Quote::Bare if identifier(name) => name.into(),
        Quote::Raw(hashes) => {
          let delimiter = "#".repeat(hashes);

          if name.contains(&format!("\"{delimiter}")) {
            format!("{name:?}")
          } else {
            format!("r{delimiter}\"{name}\"{delimiter}")
          }
        },
        _ => format!("{name:?}"),
      }
    };

    let kinds = kinds
      .iter()
      .filter_map(|kind| USAGE_KINDS.iter().find(|(_, candidate)| candidate == kind))
      .map(|&(code, _)| code)
      .collect::<Vec<_>>()
      .join(", ");

    let detail = if kinds.is_empty() { format!("0x{id:04X}") } else { format!("0x{id:04X} · {kinds}") };

    Some(Candidate {
      label: name.into(),
      detail: Some(detail),
      insertion,
      kind,
    })
  }

  fn generated_prefix(&self, name_prefix: &str) -> Option<NumberPrefix> {
    if let Some(numeric) = &self.numeric {
      return Some(numeric.clone());
    }

    let name = format!("{} ", name_prefix.to_lowercase());

    if name.starts_with(&self.lower) {
      return NumberPrefix::parse("");
    }

    let digits = self.lower.strip_prefix(&name)?;
    digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| NumberPrefix::parse(digits)).flatten()
  }
}

fn identifier(name: &str) -> bool {
  let mut bytes = name.bytes();
  match bytes.next() {
    Some(b'a'..=b'z' | b'A'..=b'Z') => {},
    Some(b'_') if name.len() > 1 => {},
    _ => return false,
  }

  bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

#[derive(Clone)]
struct NumberPrefix {
  radix: u32,
  digits: String,
}

impl NumberPrefix {
  fn parse(prefix: &str) -> Option<Self> {
    let prefix = prefix.to_ascii_lowercase();

    let (radix, digits) = if let Some(rest) = prefix.strip_prefix("0x") {
      (16, rest)
    } else if let Some(rest) = prefix.strip_prefix("0o") {
      (8, rest)
    } else if let Some(rest) = prefix.strip_prefix("0b") {
      (2, rest)
    } else {
      (10, prefix.as_str())
    };

    let digits = digits.replace('_', "");

    digits.chars().all(|ch| ch.is_digit(radix)).then_some(Self { radix, digits })
  }

  fn marker(&self) -> &'static str {
    match self.radix {
      16 => "0x",
      8 => "0o",
      2 => "0b",
      _ => "",
    }
  }

  fn render(&self, id: u16) -> String {
    match self.radix {
      16 => format!("0x{id:x}"),
      8 => format!("0o{id:o}"),
      2 => format!("0b{id:b}"),
      _ => id.to_string(),
    }
  }

  fn matches(&self, start: u16, end: u16) -> impl Iterator<Item = u16> + '_ {
    let parsed = u32::from_str_radix(&self.digits, self.radix).ok().filter(|&n| n <= u32::from(end));

    let start = u32::from(start);
    let end = u32::from(end);
    let mut power = 1u32;

    std::iter::from_fn(move || {
      let current = power;
      power = power.checked_mul(self.radix).unwrap_or(0);

      if current == 0 || current > end.max(1) {
        return None;
      }

      if self.digits.is_empty() {
        power = 0;
        return Some(start..=end);
      }

      let n = parsed?;
      let lower = n.checked_mul(current)?;

      if lower > end || (n == 0 && current > 1) {
        return None;
      }

      let upper = lower.saturating_add(current - 1);

      Some(start.max(lower)..=end.min(upper))
    })
    .flatten()
    .map(|id| id as u16)
  }
}
