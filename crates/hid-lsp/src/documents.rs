use std::collections::HashMap;
use std::ops::Range as Span;

use anyhow::Result;
use hid_dsl::{Analysis, DiagnosticCode, language, syntax_errors};
use lsp_types::{
  CompletionList, Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, DiagnosticTag, Hover, HoverContents,
  Location, MarkupContent, MarkupKind, NumberOrString, PublishDiagnosticsParams, SemanticTokens, TextDocumentItem,
  TextDocumentPositionParams, Uri, VersionedTextDocumentIdentifier,
};
use tree_sitter::{Parser, Tree};

use crate::highlight::Highlighter;
use crate::hut::Descriptions;
use crate::positions::Lines;
use crate::{completion, embedded, hover};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_DIAGNOSTICS: usize = 100;

struct Region {
  span: Span<usize>,
  tree: Tree,
  analysis: Analysis,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
  Standalone,
  Rust,
}

struct Snapshot {
  host: Host,
  version: i32,
  text: String,
  lines: Lines,
  regions: Vec<Region>,
  omitted: bool,
}

impl Snapshot {
  fn region_at(&self, offset: usize) -> Option<&Region> {
    let index = self.regions.partition_point(|region| region.span.start <= offset).checked_sub(1)?;
    let region = &self.regions[index];
    (offset <= region.span.end).then_some(region)
  }

  fn range(&self, region: &Region, span: Span<usize>) -> Option<lsp_types::Range> {
    if span.start > span.end || span.end > region.span.len() {
      return None;
    }

    self.lines.range(&self.text, region.span.start + span.start..region.span.start + span.end)
  }

  fn lsp_diagnostics(&self, uri: &Uri) -> Vec<Diagnostic> {
    if self.omitted && self.host == Host::Standalone {
      return vec![Diagnostic {
        severity: Some(DiagnosticSeverity::WARNING),
        code: Some(NumberOrString::String("document.too-large".into())),
        source: Some("hid".into()),
        message: "document exceeds analysis limit of 1 MiB".into(),
        ..Diagnostic::default()
      }];
    }

    let mut out = Vec::new();

    for region in &self.regions {
      let limit = MAX_DIAGNOSTICS - out.len();

      if limit == 0 {
        break;
      }

      let syntax = syntax_errors(region.tree.root_node(), limit);

      out.extend(
        syntax
          .iter()
          .chain(&region.analysis.diagnostics)
          .map(|finding| (finding, false))
          .chain(region.analysis.hints.iter().map(|hint| (hint, true)))
          .filter_map(|(finding, hint)| {
            let map = |span| self.range(region, span);

            Some(Diagnostic {
              range: map(finding.span.clone())?,
              severity: Some(if hint { DiagnosticSeverity::HINT } else { DiagnosticSeverity::ERROR }),
              tags: hint.then(|| vec![DiagnosticTag::UNNECESSARY]),

              code: Some(NumberOrString::String(finding.code.as_str().into())),
              source: Some("hid".into()),
              message: finding.message.clone(),
              related_information: finding.related.clone().and_then(map).map(|range| {
                vec![DiagnosticRelatedInformation {
                  location: Location::new(uri.clone(), range),
                  message: related_label(finding.code).into(),
                }]
              }),
              ..Diagnostic::default()
            })
          })
          .take(limit),
      );
    }

    out
  }

  fn diagnostics(&self, uri: Uri) -> PublishDiagnosticsParams {
    let diagnostics = self.lsp_diagnostics(&uri);
    PublishDiagnosticsParams::new(uri, diagnostics, Some(self.version))
  }
}

fn related_label(code: DiagnosticCode) -> &'static str {
  match code {
    DiagnosticCode::DuplicateFieldProperty => "previous occurrence of this property",
    DiagnosticCode::DuplicateUsageKind => "first occurrence of this usage kind",
    DiagnosticCode::IncompatibleUsageKinds | DiagnosticCode::UsageCollision => "previous usage declaration",
    DiagnosticCode::MixedReportIds => "first report establishes whether report IDs are used",
    DiagnosticCode::PageCollision => "conflicting usage page declaration",
    DiagnosticCode::UnalignedReport => "last item in the report payload",
    _ => "related source location",
  }
}

pub struct Documents {
  documents: HashMap<Uri, Snapshot>,
  descriptions: Descriptions,
  parser: Parser,
  rust: Parser,
}

impl Documents {
  pub fn new(descriptions: Descriptions) -> Result<Self> {
    let mut parser = Parser::new();

    parser.set_language(&language())?;

    let mut rust = Parser::new();

    rust.set_language(&tree_sitter_rust::LANGUAGE.into())?;

    Ok(Self {
      documents: HashMap::new(),
      descriptions,
      parser,
      rust,
    })
  }

  fn replace(&mut self, uri: Uri, host: Host, version: i32, mut text: String) -> Option<PublishDiagnosticsParams> {
    let omitted = text.len() > MAX_BYTES;

    let mut regions = Vec::new();

    if omitted {
      text = String::new();
    } else {
      let bodies = match host {
        Host::Standalone => vec![embedded::Body {
          span: 0..text.len(),
          grammar: embedded::Grammar::Hid,
        }],
        Host::Rust => embedded::bodies(&self.rust.parse(&text, None)?, &text),
      };
      for body in bodies {
        let source = &text[body.span.clone()];

        let tree = match body.grammar {
          embedded::Grammar::Hid => self.parser.parse(source, None)?,
        };

        regions.push(Region {
          span: body.span,
          analysis: Analysis::new(source, &tree),
          tree,
        });
      }
    }

    let snapshot = Snapshot {
      host,
      version,
      lines: Lines::new(&text),
      text,
      regions,
      omitted,
    };

    let diagnostics = snapshot.diagnostics(uri.clone());

    self.documents.insert(uri, snapshot);

    Some(diagnostics)
  }

  pub fn open(&mut self, document: TextDocumentItem) -> Option<PublishDiagnosticsParams> {
    let host = match document.language_id.as_str() {
      "hid" => Host::Standalone,
      "rust" => Host::Rust,
      _ => return None,
    };

    if self.documents.contains_key(&document.uri) {
      return None;
    }

    self.replace(document.uri, host, document.version, document.text)
  }

  pub fn change(
    &mut self,
    document: VersionedTextDocumentIdentifier,
    text: String,
  ) -> Option<PublishDiagnosticsParams> {
    let current = self.documents.get(&document.uri)?;
    if document.version <= current.version {
      return None;
    }

    self.replace(document.uri, current.host, document.version, text)
  }

  pub fn close(&mut self, uri: Uri) -> Option<PublishDiagnosticsParams> {
    let old = self.documents.remove(&uri)?;
    Some(PublishDiagnosticsParams::new(uri, Vec::new(), Some(old.version)))
  }

  pub fn tokens(&self, uri: &Uri, highlighter: &Highlighter) -> Option<SemanticTokens> {
    let document = self.documents.get(uri)?;

    if document.host != Host::Rust {
      return None;
    }

    let regions = document.regions.iter().map(|region| (region.span.clone(), region.tree.root_node()));
    Some(highlighter.tokens(&document.text, &document.lines, regions))
  }

  pub fn hover(&self, params: TextDocumentPositionParams) -> Option<Hover> {
    let snapshot = self.documents.get(&params.text_document.uri)?;
    let offset = snapshot.lines.offset(&snapshot.text, params.position)?;
    let region = snapshot.region_at(offset)?;

    if offset == region.span.end {
      return None;
    }

    let (span, value) = hover::describe(
      &snapshot.text[region.span.clone()],
      region.tree.root_node(),
      &region.analysis,
      &self.descriptions,
      offset - region.span.start,
    )?;

    Some(Hover {
      contents: HoverContents::Markup(MarkupContent {
        kind: MarkupKind::Markdown,
        value,
      }),

      range: Some(snapshot.range(region, span)?),
    })
  }

  pub fn complete(&self, params: TextDocumentPositionParams) -> Option<CompletionList> {
    let snapshot = self.documents.get(&params.text_document.uri)?;

    let offset = snapshot.lines.offset(&snapshot.text, params.position)?;

    let index = snapshot.regions.partition_point(|region| region.span.start <= offset).checked_sub(1)?;

    let region = &snapshot.regions[index];

    if offset > region.span.end {
      return None;
    }

    completion::complete(
      &snapshot.text[region.span.clone()],
      region.tree.root_node(),
      &region.analysis,
      offset - region.span.start,
      |span| {
        let range = snapshot.range(region, span)?;
        (range.start.line == params.position.line && range.end.line == params.position.line).then_some(range)
      },
    )
  }
}
