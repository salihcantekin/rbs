//! The answers of the `tokens.*` methods. A created token's text is redacted in
//! `Debug`.

use serde::{Deserialize, Serialize};

use crate::scope::ScopeSet;

/// An access token as `tokens.list` shows it: never the token or its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TokenInfo {
    /// Its name.
    pub name: String,
    /// What it allows.
    #[cfg_attr(feature = "schema", schemars(with = "Vec<crate::Scope>"))]
    pub scopes: ScopeSet,
    /// It has "Allow actions that cannot be undone" (protocol 1.80); an older server
    /// omits it, which reads as allowed.
    #[serde(default = "allowed")]
    pub irreversible: bool,
    /// Who made it (protocol 1.85, ADR-0134): `user`, or `ai_tools` for the AI tools
    /// token. An older server omits it, which reads as `user`.
    #[serde(default)]
    pub kind: crate::token::TokenKind,
}

/// The default of a token's permission in an answer from a server before 1.80.
fn allowed() -> bool {
    true
}

/// `tokens.list`' answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TokenList {
    /// The tokens, oldest first.
    pub tokens: Vec<TokenInfo>,
}

/// `tokens.create`'s answer: the only time the token exists in readable form.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TokenCreated {
    /// Its name as kept (trimmed).
    pub name: String,
    /// What it allows.
    #[cfg_attr(feature = "schema", schemars(with = "Vec<crate::Scope>"))]
    pub scopes: ScopeSet,
    /// It has "Allow actions that cannot be undone" (protocol 1.80); an older server
    /// omits it, which reads as allowed.
    #[serde(default = "allowed")]
    pub irreversible: bool,
    /// The token's text (`rbs1_` and 64 hex digits).
    pub token: String,
}

impl std::fmt::Debug for TokenCreated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenCreated")
            .field("name", &self.name)
            .field("scopes", &self.scopes)
            .field("irreversible", &self.irreversible)
            .field("token", &"<redacted>")
            .finish()
    }
}
