use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::Parser;
use lsp_server::{Connection, ErrorCode, Message, Notification, Response};
use lsp_types::notification::{
  DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Notification as _, PublishDiagnostics,
};
use lsp_types::request::{Completion, HoverRequest, Request as _, SemanticTokensFullRequest, Shutdown};
use lsp_types::{
  CompletionOptions, HoverParams, HoverProviderCapability, InitializeParams, InitializeResult, PositionEncodingKind,
  PublishDiagnosticsParams, SemanticTokensParams, ServerCapabilities, ServerInfo, TextDocumentSyncCapability,
  TextDocumentSyncKind, TextDocumentSyncOptions,
};

use crate::documents::Documents;
use crate::highlight::Highlighter;
use crate::hut::Descriptions;

mod completion;
mod documents;
mod embedded;
mod highlight;
mod hover;
mod hut;
mod positions;

#[derive(Parser)]
#[command(about = "language server for HID descriptors", version)]
struct Cli {
  /// download pinned USB-IF PDF and build hover cache before exiting
  #[arg(long, conflicts_with = "import_hut")]
  download_hut: bool,
  /// build hover cache from local copy of pinned PDF before exiting
  #[arg(long, value_name = "PDF")]
  import_hut: Option<PathBuf>,
  /// override local HUT description cache path
  #[arg(long, value_name = "FILE")]
  hut_cache: Option<PathBuf>,
}

fn main() -> Result<()> {
  let args = Cli::parse();

  let cache = args.hut_cache.or_else(hut::default_path);
  if args.download_hut || args.import_hut.is_some() {
    let path = cache.context("no user cache directory\n\nhelp: specify `--hut-cache FILE`")?;
    return hut::install(&path, args.import_hut.as_deref());
  }

  let descriptions = cache.and_then(|path| match hut::load(&path) {
    Ok(cache) => cache,
    Err(error) => {
      eprintln!("ignoring HUT description cache `{}`: {error:#}", path.display());
      None
    },
  });

  let (connection, io_threads) = Connection::stdio();
  let result = run(&connection, descriptions.unwrap_or_default());
  drop(connection);

  result?;

  io_threads.join()?;

  Ok(())
}

fn run(connection: &Connection, descriptions: Descriptions) -> Result<()> {
  let (id, params) = connection.initialize_start()?;

  let params: InitializeParams = serde_json::from_value(params)?;

  // keep semantic tokens off in VS Code to preserve Rust highlighting
  let zed = params.client_info.is_some_and(|client| client.name == "Zed" || client.name.starts_with("Zed "));

  let highlighter = zed.then(Highlighter::new).transpose()?;

  let capabilities = ServerCapabilities {
    position_encoding: Some(PositionEncodingKind::UTF16),
    text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
      open_close: Some(true),
      change: Some(TextDocumentSyncKind::FULL),
      ..TextDocumentSyncOptions::default()
    })),
    completion_provider: Some(CompletionOptions {
      trigger_characters: Some(vec![":".into()]),
      ..CompletionOptions::default()
    }),
    hover_provider: Some(HoverProviderCapability::Simple(true)),
    semantic_tokens_provider: zed.then(Highlighter::capabilities),
    ..ServerCapabilities::default()
  };

  let initialized = InitializeResult {
    capabilities,
    server_info: Some(ServerInfo {
      name: "hid-lsp".into(),
      version: Some(env!("CARGO_PKG_VERSION").into()),
    }),
  };

  connection.initialize_finish(id, serde_json::to_value(initialized)?)?;

  let mut documents = Documents::new(descriptions)?;
  let mut shutdown = false;

  for message in &connection.receiver {
    match message {
      Message::Request(request) => {
        let response = if shutdown {
          Response::new_err(request.id, ErrorCode::InvalidRequest as i32, "server is shut down".into())
        } else if request.method == Shutdown::METHOD {
          shutdown = true;
          Response::new_ok(request.id, ())
        } else {
          match request.method.as_str() {
            Completion::METHOD => match serde_json::from_value::<lsp_types::CompletionParams>(request.params) {
              Ok(params) => Response::new_ok(request.id, documents.complete(params.text_document_position)),
              Err(_) => {
                Response::new_err(request.id, ErrorCode::InvalidParams as i32, "invalid completion parameters".into())
              },
            },
            HoverRequest::METHOD => match serde_json::from_value::<HoverParams>(request.params) {
              Ok(params) => Response::new_ok(request.id, documents.hover(params.text_document_position_params)),
              Err(_) => {
                Response::new_err(request.id, ErrorCode::InvalidParams as i32, "invalid hover parameters".into())
              },
            },
            SemanticTokensFullRequest::METHOD if let Some(highlighter) = &highlighter => {
              match serde_json::from_value::<SemanticTokensParams>(request.params) {
                Ok(params) => Response::new_ok(request.id, documents.tokens(&params.text_document.uri, highlighter)),
                Err(_) => Response::new_err(
                  request.id,
                  ErrorCode::InvalidParams as i32,
                  "invalid semantic token parameters".into(),
                ),
              }
            },
            _ => Response::new_err(request.id, ErrorCode::MethodNotFound as i32, "unsupported request".into()),
          }
        };

        connection.sender.send(response.into())?;
      },
      Message::Notification(notification) if notification.method == "exit" => {
        if !shutdown {
          bail!("client exited without sending `shutdown`");
        }
        return Ok(());
      },
      Message::Notification(notification) if !shutdown => {
        if let Some(diagnostics) = update_documents(&mut documents, notification) {
          connection.sender.send(Notification::new(PublishDiagnostics::METHOD.into(), diagnostics).into())?;
        }
      },
      _ => {},
    }
  }

  Ok(())
}

fn update_documents(documents: &mut Documents, notification: Notification) -> Option<PublishDiagnosticsParams> {
  match notification.method.as_str() {
    DidOpenTextDocument::METHOD => {
      let params = serde_json::from_value::<lsp_types::DidOpenTextDocumentParams>(notification.params).ok()?;
      documents.open(params.text_document)
    },
    DidChangeTextDocument::METHOD => {
      let params = serde_json::from_value::<lsp_types::DidChangeTextDocumentParams>(notification.params).ok()?;

      if params.content_changes.iter().any(|change| change.range.is_some() || change.range_length.is_some()) {
        return None;
      }

      documents.change(params.text_document, params.content_changes.into_iter().last()?.text)
    },
    DidCloseTextDocument::METHOD => {
      let params = serde_json::from_value::<lsp_types::DidCloseTextDocumentParams>(notification.params).ok()?;
      documents.close(params.text_document.uri)
    },
    _ => None,
  }
}
