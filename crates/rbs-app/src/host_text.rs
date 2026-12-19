//! Words for the messages the studio host sends (ADR-0215 decision 7): the window
//! renders a `Message` from an update, and rebuilds one from a control API error's
//! `error.data.text`, falling back to its English `error.message`.

use std::sync::{Arc, PoisonError, RwLock};

use rbs_api::ApiError;
use rbs_ui::text::{Catalogue, Message, render};

/// The catalogue the windows show: English until a language is set (ADR-0273
/// decision 6). Read on the UI thread when text is built, never on a hot path.
static CATALOGUE: RwLock<Option<Arc<Catalogue>>> = RwLock::new(None);

fn catalogue() -> Arc<Catalogue> {
    CATALOGUE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| Arc::new(Catalogue::english()))
}

/// Shows every message from now on in `catalogue`'s words, or in English with `None`.
/// Text already built stays as it is until the window builds it again.
pub fn set_catalogue(catalogue: Option<Catalogue>) {
    *CATALOGUE.write().unwrap_or_else(PoisonError::into_inner) = catalogue.map(Arc::new);
}

/// `message` in the window's words.
pub fn text(message: &Message) -> String {
    render(message, &catalogue())
}

/// The window's words for `message`, or nothing for `None` (a note that is only
/// shown while something is missing).
pub fn or_empty(message: Option<Message>) -> String {
    message.map(|m| text(&m)).unwrap_or_default()
}

/// Notes (the user session's and the window's own) as one message, in order, or
/// `None` when there are none.
pub fn lines(lines: &[Message]) -> Option<Message> {
    Message::joined(lines.iter().cloned())
}

/// Why Go live is refused while no destination of the canvas is on (ADR-0148
/// decision 8).
pub fn streaming_off() -> String {
    text(&Message::stream_streaming_off())
}

/// What the window shows for a refused API call: the message in `error.data.text`
/// when there is one, else `error.message`.
pub fn api_error_text(error: &ApiError) -> String {
    error
        .text()
        .and_then(|v| serde_json::from_value::<Message>(v.clone()).ok())
        .map_or_else(|| error.message.clone(), |m| text(&m))
}

#[cfg(test)]
mod tests {
    use rbs_api::ErrorKind;

    use super::*;

    #[test]
    fn an_api_error_shows_its_message_or_its_english() {
        let m = Message::error_detail("End the stream first.");
        let with = ApiError::new(ErrorKind::Conflict, "ignored")
            .with_text(serde_json::to_value(&m).expect("serialises"));
        assert_eq!(api_error_text(&with), "End the stream first.");
        let without = ApiError::new(ErrorKind::Conflict, "No message id.");
        assert_eq!(api_error_text(&without), "No message id.");
        let broken = ApiError::new(ErrorKind::Conflict, "Fallback.")
            .with_text(serde_json::json!({"id": "no.such-id", "args": {}}));
        assert_eq!(api_error_text(&broken), "Fallback.");
    }
}
