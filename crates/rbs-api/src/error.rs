//! Typed errors. `kind` is the stable machine-readable error (`error.data.kind` on the
//! wire); `message` is for logs. Clients treat unknown kinds generically.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The stable error kinds of protocol version 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorKind {
    /// The message is not JSON.
    ParseError,
    /// The message is JSON but not a JSON-RPC 2.0 request.
    InvalidRequest,
    /// No method of this name.
    MethodNotFound,
    /// The method's parameters do not match its schema.
    InvalidParams,
    /// A server bug; the message says what.
    Internal,
    /// A JSON array of requests (refused in version 1).
    BatchUnsupported,
    /// None of the client's protocol versions is supported.
    UnsupportedProtocol,
    /// The method needs an authenticated session.
    NotAuthenticated,
    /// The token is unknown or wrong (the same for both).
    AuthFailed,
    /// The method needs a scope the session does not have.
    ScopeDenied,
    /// The token lacks the irreversible-actions permission (protocol 1.76,
    /// ADR-0052 decision 4); `data.reason` says why.
    NotPermitted,
    /// The session's request queue is full.
    Busy,
    /// The session sends requests faster than its rate limit.
    RateLimited,
    /// The message is larger than allowed.
    MessageTooLarge,
    /// The object named does not exist.
    NotFound,
    /// The request conflicts with the current state (for example a recording runs).
    Conflict,
    /// An undo record was used out of order.
    UndoConflict,
    /// An explicit file already exists; it is never overwritten.
    FileExists,
    /// The request was valid but could not be carried out; the message says why.
    Failed,
    /// The API may not do this whatever the token's scope (protocol 1.75): for
    /// example writing a text source's `file` (ADR-0129 decision 8).
    Forbidden,
    /// The answer is being prepared; ask again shortly (protocol 1.75): for example
    /// `text.fonts` before the first font list exists (ADR-0129 decision 7).
    NotReady,
}

impl ErrorKind {
    /// Its name on the wire.
    pub const fn name(self) -> &'static str {
        match self {
            ErrorKind::ParseError => "parse_error",
            ErrorKind::InvalidRequest => "invalid_request",
            ErrorKind::MethodNotFound => "method_not_found",
            ErrorKind::InvalidParams => "invalid_params",
            ErrorKind::Internal => "internal",
            ErrorKind::BatchUnsupported => "batch_unsupported",
            ErrorKind::UnsupportedProtocol => "unsupported_protocol",
            ErrorKind::NotAuthenticated => "not_authenticated",
            ErrorKind::AuthFailed => "auth_failed",
            ErrorKind::ScopeDenied => "scope_denied",
            ErrorKind::NotPermitted => "not_permitted",
            ErrorKind::Busy => "busy",
            ErrorKind::RateLimited => "rate_limited",
            ErrorKind::MessageTooLarge => "message_too_large",
            ErrorKind::NotFound => "not_found",
            ErrorKind::Conflict => "conflict",
            ErrorKind::UndoConflict => "undo_conflict",
            ErrorKind::FileExists => "file_exists",
            ErrorKind::Failed => "failed",
            ErrorKind::Forbidden => "forbidden",
            ErrorKind::NotReady => "not_ready",
        }
    }

    /// The JSON-RPC error code: the standard codes for JSON-RPC errors, and fixed
    /// codes in the server range for the rest.
    pub const fn code(self) -> i32 {
        match self {
            ErrorKind::ParseError => -32700,
            ErrorKind::InvalidRequest => -32600,
            ErrorKind::MethodNotFound => -32601,
            ErrorKind::InvalidParams => -32602,
            ErrorKind::Internal => -32603,
            ErrorKind::NotAuthenticated => -32001,
            ErrorKind::AuthFailed => -32002,
            ErrorKind::UnsupportedProtocol => -32003,
            ErrorKind::ScopeDenied => -32010,
            ErrorKind::NotPermitted => -32012,
            ErrorKind::Busy => -32020,
            ErrorKind::RateLimited => -32021,
            ErrorKind::MessageTooLarge => -32022,
            ErrorKind::BatchUnsupported => -32023,
            ErrorKind::NotFound => -32030,
            ErrorKind::Conflict => -32031,
            ErrorKind::UndoConflict => -32032,
            ErrorKind::FileExists => -32033,
            ErrorKind::Failed => -32040,
            ErrorKind::Forbidden => -32011,
            ErrorKind::NotReady => -32024,
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// An error answer to a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// What went wrong, machine-readable.
    pub kind: ErrorKind,
    /// What went wrong, in words for logs.
    pub message: String,
    /// Members added to the wire's `error.data` beside `kind` (protocol 1.54): an
    /// object, or `None`. A `kind` member here is dropped, so it never overrides the
    /// error's kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Map<String, serde_json::Value>>,
}

impl ApiError {
    /// An error of `kind`.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            data: None,
        }
    }

    /// An error of `kind` whose wire `error.data` carries `data`'s members beside
    /// `kind` (protocol 1.54). A `kind` or `text` member in `data` is dropped: `text`
    /// is set only by [`ApiError::with_text`] (protocol 1.135).
    pub fn with_data(
        kind: ErrorKind,
        message: impl Into<String>,
        mut data: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        data.remove("kind");
        data.remove("text");
        Self {
            kind,
            message: message.into(),
            data: Some(data),
        }
    }

    /// The same error with `error.data.text` (protocol 1.135, ADR-0215 decision 6):
    /// the message the window renders, as `{ "id": ..., "args": { ... } }`. `message`
    /// stays its English rendering. Other `data` members are kept.
    #[must_use]
    pub fn with_text(mut self, text: serde_json::Value) -> Self {
        self.data
            .get_or_insert_with(serde_json::Map::new)
            .insert("text".to_owned(), text);
        self
    }

    /// `error.data.text`, when the error carries a message id (protocol 1.135).
    pub fn text(&self) -> Option<&serde_json::Value> {
        self.data.as_ref()?.get("text")
    }

    /// The wire's `error.data` object: `kind`, then the added members.
    pub fn wire_data(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        out.insert(
            "kind".to_owned(),
            serde_json::Value::String(self.kind.name().to_owned()),
        );
        if let Some(data) = &self.data {
            for (k, v) in data {
                if k != "kind" {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        out
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for ApiError {}
