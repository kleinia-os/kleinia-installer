//! Which of the translations embedded in this build are complete enough to be offered.
//!
//! Every `po/<lang>/readymade.ftl` is embedded at compile time, but most of them are only partly
//! translated. Fluent completes a missing message from the fallback language, so offering such a
//! translation would show an interface that switches between two languages line by line. A
//! language is therefore offered only when its translation is complete:
//!
//! - it is missing at most [`MAX_MISSING_KEYS`] of the messages in [`REFERENCE_LANG`], and
//! - every message it has uses exactly the same `{ $variable }` placeholders as the reference, so
//!   no value the interface passes is dropped from the text.
//!
//! Nothing here names a particular language: completing `po/<lang>/readymade.ftl` is all it takes
//! for a language to be offered, and no code has to change.

use crate::Localizations;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

/// The translation every other translation is compared against. It defines the messages the
/// interface asks for.
pub const REFERENCE_LANG: &str = "en-US";

/// How many messages of the reference translation a language may be missing and still be offered.
pub const MAX_MISSING_KEYS: usize = 0;

/// A message id, mapped to the `{ $variable }` placeholders used in its value.
type Messages = BTreeMap<String, BTreeSet<String>>;

/// The messages of the embedded translation of `lang`, or `None` if this build has none.
fn messages_of(lang: &str) -> Option<Messages> {
    let file = Localizations::get(&format!("{lang}/readymade.ftl"))?;
    let source = std::str::from_utf8(&file.data).ok()?;
    Some(parse_messages(source))
}

fn reference_messages() -> &'static Messages {
    static MESSAGES: OnceLock<Messages> = OnceLock::new();
    MESSAGES
        .get_or_init(|| messages_of(REFERENCE_LANG).expect("the reference translation is embedded"))
}

/// The message ids translated for `lang`, or `None` if this build has no translation for it.
#[must_use]
pub fn keys_of(lang: &str) -> Option<BTreeSet<String>> {
    messages_of(lang).map(|messages| messages.into_keys().collect())
}

/// The message ids of the reference translation.
#[must_use]
pub fn reference_keys() -> &'static BTreeSet<String> {
    static KEYS: OnceLock<BTreeSet<String>> = OnceLock::new();
    KEYS.get_or_init(|| reference_messages().keys().cloned().collect())
}

/// Whether the translation of `lang` is complete enough to be offered to users.
///
/// A build without a translation for `lang` never reaches this.
#[must_use]
pub fn is_releasable(lang: &str) -> bool {
    let Some(keys) = keys_of(lang) else {
        return false;
    };
    if reference_keys().difference(&keys).count() > MAX_MISSING_KEYS {
        return false;
    }
    messages_of(lang).is_some_and(|messages| {
        // a message that is missing altogether was already counted above, so only the messages
        // that are there need to keep the placeholders of the reference
        reference_messages()
            .iter()
            .all(|(key, variables)| messages.get(key).is_none_or(|found| found == variables))
    })
}

/// Split a Fluent file into message ids and the placeholders of each value.
///
/// Only the shape needed here is recognised: a message starts on an unindented line holding an
/// identifier and `=`, and runs to the next such line, so continuation lines and attributes stay
/// with the message they belong to. Comments and blank lines belong to no message.
fn parse_messages(source: &str) -> Messages {
    let mut messages = Messages::new();
    let mut current: Option<(String, String)> = None;
    for line in source.lines() {
        match split_message(line) {
            Some((id, value)) => {
                if let Some((id, value)) = current.replace((id.to_owned(), value.to_owned())) {
                    messages.insert(id, placeholders(&value));
                }
            }
            None => {
                if let Some((_, value)) = &mut current {
                    value.push('\n');
                    value.push_str(line);
                }
            }
        }
    }
    if let Some((id, value)) = current {
        messages.insert(id, placeholders(&value));
    }
    messages
}

/// The identifier and the start of the value of a line that begins a message.
fn split_message(line: &str) -> Option<(&str, &str)> {
    let id_len = identifier_len(line);
    let id = line.get(..id_len)?;
    if !id.starts_with(|first: char| first.is_ascii_alphabetic()) {
        return None;
    }
    let value = line.get(id_len..)?.trim_start().strip_prefix('=')?;
    Some((id, value))
}

/// The placeholders of a message value, as `{ $variable }` spells them.
fn placeholders(value: &str) -> BTreeSet<String> {
    let mut variables = BTreeSet::new();
    let mut rest = value;
    while let Some((_, after)) = rest.split_once('$') {
        let len = identifier_len(after);
        if let Some(name) = after.get(..len) {
            variables.insert(name.to_owned());
        }
        rest = after.get(len..).unwrap_or_default();
    }
    variables
}

/// The length of the message identifier or variable name that `text` starts with.
fn identifier_len(text: &str) -> usize {
    text.bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_is_complete() {
        assert!(is_releasable(REFERENCE_LANG));
        assert_eq!(keys_of(REFERENCE_LANG).as_ref(), Some(reference_keys()));
    }

    #[test]
    fn incomplete_translations_are_refused() {
        // `zh-Hant` has a fifth of the messages, `de` is missing most of them and drops the
        // distro name from `page-welcome-install`.
        assert!(!is_releasable("zh-Hant"));
        assert!(!is_releasable("de"));
        assert!(!is_releasable("en-XX"));
    }

    #[test]
    fn every_released_language_is_complete() {
        for lang in crate::RELEASED_LANGS.iter() {
            let lang = lang.to_string();
            let messages = messages_of(&lang).expect("released languages are embedded");
            assert!(is_releasable(&lang), "{lang} is listed but incomplete");
            assert_eq!(
                messages.keys().collect::<Vec<_>>(),
                reference_keys().iter().collect::<Vec<_>>(),
                "{lang} does not translate the same messages"
            );
            assert_eq!(
                &messages,
                reference_messages(),
                "{lang} renders a message with other placeholders"
            );
        }
    }
}
