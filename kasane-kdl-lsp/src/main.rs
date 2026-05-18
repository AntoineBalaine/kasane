//! kasane-kdl-lsp — LSP server for kasane.kdl plugin configuration.
//!
//! Run as `kasane-kdl-lsp` from the editor's language-server launcher.
//! The server speaks LSP over stdio. It loads the aggregated plugin
//! settings schema once at start; reload is on-disk-driven (a future
//! enhancement can watch the schema file).
//!
//! Capabilities advertised:
//! - textDocument/didOpen, didChange, didClose
//! - textDocument/publishDiagnostics
//! - textDocument/completion

use anyhow::{Result, anyhow};
use kasane_kdl_lsp::{
    complete::{Completion, CompletionKind, complete_at_offset},
    hover::hover_at_offset,
    load_schema, offset_to_position, position_to_offset,
    validate::{Diagnostic as KdlDiagnostic, Severity, validate},
};
use lsp_server::{Connection, ExtractError, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionParams, CompletionResponse,
    Diagnostic, DiagnosticSeverity, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, Hover, HoverContents, HoverParams, HoverProviderCapability,
    InitializeParams, MarkupContent, MarkupKind, OneOf, Position, PublishDiagnosticsParams, Range,
    ServerCapabilities, TextDocumentSyncCapability, TextDocumentSyncKind, Url,
    notification::{
        DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
        Notification as LspNotificationTrait, PublishDiagnostics,
    },
    request::{Completion as CompletionRequest, HoverRequest},
};
use serde_json::Value;
use std::collections::HashMap;

struct State {
    schema: Value,
    docs: HashMap<Url, String>,
}

fn main() -> Result<()> {
    let (connection, io_threads) = Connection::stdio();
    let server_capabilities = serde_json::to_value(ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![" ".into(), "{".into(), "\"".into()]),
            ..Default::default()
        }),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(false)),
        ..Default::default()
    })?;
    let init_params = connection.initialize(server_capabilities)?;
    let _params: InitializeParams = serde_json::from_value(init_params)?;

    let schema = load_schema().unwrap_or_else(|| serde_json::json!({}));
    let mut state = State {
        schema,
        docs: HashMap::new(),
    };

    main_loop(&connection, &mut state)?;
    io_threads.join()?;
    Ok(())
}

fn main_loop(connection: &Connection, state: &mut State) -> Result<()> {
    for msg in &connection.receiver {
        match msg {
            Message::Request(req) => {
                if connection.handle_shutdown(&req)? {
                    return Ok(());
                }
                if let Some(response) = handle_request(req, state)? {
                    connection.sender.send(Message::Response(response))?;
                }
            }
            Message::Notification(n) => handle_notification(connection, n, state)?,
            Message::Response(_) => {}
        }
    }
    Ok(())
}

fn handle_request(req: Request, state: &State) -> Result<Option<Response>> {
    let req = match cast::<CompletionRequest>(req) {
        Ok((id, params)) => return Ok(Some(handle_completion(id, params, state))),
        Err(ExtractError::MethodMismatch(req)) => req,
        Err(ExtractError::JsonError { method, error }) => {
            return Err(anyhow!("malformed `{method}` request: {error}"));
        }
    };
    let req = match cast::<HoverRequest>(req) {
        Ok((id, params)) => return Ok(Some(handle_hover(id, params, state))),
        Err(ExtractError::MethodMismatch(req)) => req,
        Err(ExtractError::JsonError { method, error }) => {
            return Err(anyhow!("malformed `{method}` request: {error}"));
        }
    };
    // Unknown method — return null result.
    Ok(Some(Response {
        id: req.id,
        result: Some(Value::Null),
        error: None,
    }))
}

fn handle_hover(id: RequestId, params: HoverParams, state: &State) -> Response {
    let uri = params
        .text_document_position_params
        .text_document
        .uri
        .clone();
    let pos = params.text_document_position_params.position;
    let Some(text) = state.docs.get(&uri) else {
        return null_response(id);
    };
    let offset = position_to_offset(text, pos.line, pos.character);
    let Some(h) = hover_at_offset(text, offset, &state.schema) else {
        return null_response(id);
    };
    let hover = Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: h.markdown,
        }),
        range: None,
    };
    Response {
        id,
        result: Some(serde_json::to_value(hover).unwrap()),
        error: None,
    }
}

fn handle_completion(id: RequestId, params: CompletionParams, state: &State) -> Response {
    let uri = params.text_document_position.text_document.uri.clone();
    let pos = params.text_document_position.position;
    let Some(text) = state.docs.get(&uri) else {
        return null_response(id);
    };
    let offset = position_to_offset(text, pos.line, pos.character);
    let comps = complete_at_offset(text, offset, &state.schema);
    let items: Vec<CompletionItem> = comps.into_iter().map(to_lsp_completion).collect();
    Response {
        id,
        result: Some(serde_json::to_value(CompletionResponse::Array(items)).unwrap()),
        error: None,
    }
}

fn handle_notification(
    connection: &Connection,
    n: Notification,
    state: &mut State,
) -> Result<()> {
    if let Ok(p) = cast_notif::<DidOpenTextDocument>(n.clone()) {
        on_did_open(connection, p, state)
    } else if let Ok(p) = cast_notif::<DidChangeTextDocument>(n.clone()) {
        on_did_change(connection, p, state)
    } else if let Ok(p) = cast_notif::<DidCloseTextDocument>(n.clone()) {
        on_did_close(p, state)
    } else {
        Ok(())
    }
}

fn on_did_open(
    connection: &Connection,
    params: DidOpenTextDocumentParams,
    state: &mut State,
) -> Result<()> {
    let uri = params.text_document.uri.clone();
    let text = params.text_document.text;
    state.docs.insert(uri.clone(), text.clone());
    publish_diagnostics(connection, &uri, &text, &state.schema)
}

fn on_did_change(
    connection: &Connection,
    mut params: DidChangeTextDocumentParams,
    state: &mut State,
) -> Result<()> {
    let uri = params.text_document.uri.clone();
    // We register FULL sync so each change carries a single full-text payload.
    if let Some(change) = params.content_changes.pop() {
        state.docs.insert(uri.clone(), change.text.clone());
        publish_diagnostics(connection, &uri, &change.text, &state.schema)?;
    }
    Ok(())
}

fn on_did_close(params: DidCloseTextDocumentParams, state: &mut State) -> Result<()> {
    state.docs.remove(&params.text_document.uri);
    Ok(())
}

fn publish_diagnostics(
    connection: &Connection,
    uri: &Url,
    text: &str,
    schema: &Value,
) -> Result<()> {
    let lsp_diags = match validate(text, schema) {
        Ok(diags) => diags
            .into_iter()
            .map(|d| to_lsp_diagnostic(text, d))
            .collect(),
        Err(_parse_error) => {
            // Malformed KDL — leave diagnostics empty here; the editor's
            // own KDL parser will surface syntax errors.
            Vec::new()
        }
    };
    let params = PublishDiagnosticsParams {
        uri: uri.clone(),
        diagnostics: lsp_diags,
        version: None,
    };
    connection
        .sender
        .send(Message::Notification(Notification {
            method: PublishDiagnostics::METHOD.into(),
            params: serde_json::to_value(params)?,
        }))?;
    Ok(())
}

fn to_lsp_diagnostic(text: &str, d: KdlDiagnostic) -> Diagnostic {
    let (start_line, start_char) = offset_to_position(text, d.col);
    let (end_line, end_char) = offset_to_position(text, d.col + d.len);
    Diagnostic {
        range: Range {
            start: Position {
                line: start_line,
                character: start_char,
            },
            end: Position {
                line: end_line,
                character: end_char,
            },
        },
        severity: Some(match d.severity {
            Severity::Warning => DiagnosticSeverity::WARNING,
            Severity::Error => DiagnosticSeverity::ERROR,
        }),
        message: d.message,
        source: Some("kasane-kdl-lsp".into()),
        ..Default::default()
    }
}

fn to_lsp_completion(c: Completion) -> CompletionItem {
    CompletionItem {
        label: c.label,
        kind: Some(match c.kind {
            CompletionKind::PluginId => CompletionItemKind::MODULE,
            CompletionKind::SettingKey => CompletionItemKind::PROPERTY,
            CompletionKind::EnumValue => CompletionItemKind::ENUM_MEMBER,
        }),
        detail: c.detail,
        ..Default::default()
    }
}

fn null_response(id: RequestId) -> Response {
    Response {
        id,
        result: Some(Value::Null),
        error: None,
    }
}

fn cast<R>(req: Request) -> Result<(RequestId, R::Params), ExtractError<Request>>
where
    R: lsp_types::request::Request,
    R::Params: serde::de::DeserializeOwned,
{
    req.extract(R::METHOD)
}

fn cast_notif<N>(n: Notification) -> Result<N::Params, ExtractError<Notification>>
where
    N: lsp_types::notification::Notification,
    N::Params: serde::de::DeserializeOwned,
{
    n.extract(N::METHOD)
}
