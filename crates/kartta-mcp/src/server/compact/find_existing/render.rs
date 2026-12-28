//! The plain lines of `find_existing`: a block per package or file, each definition under its path and line with its
//! signature, and what its documentation starts with below it.

use std::fmt::Write;

use kartta::Definition;
use kartta_legend::{Existing, Place};

use crate::server::compact::{counted, echoed};

/// The answer to a call of `phrasings` phrasings.
pub(super) fn existing(existing: &Existing<'_>, phrasings: usize) -> String {
    if existing.places.is_empty() {
        return "no definition other code can use shares a word with the phrasings - describe the need in other words"
            .to_owned();
    }
    let mut text = format!(
        "{} that may already do it, the best first, for {}\n",
        counted(existing.places.len(), "place", "places"),
        counted(phrasings, "phrasing", "phrasings"),
    );
    let mut vendored = false;
    for place in &existing.places {
        text.push('\n');
        if place.vendored && !vendored {
            text.push_str("vendored code:\n");
            vendored = true;
        }
        push_place(&mut text, place);
    }
    if existing.more_definitions > 0 {
        text.push_str("\n(not shown: at least ");
        if existing.more_places > 0 {
            let _ = write!(
                text,
                "{}, ",
                counted(existing.more_places, "place", "places")
            );
        }
        let _ = write!(
            text,
            "{} with the phrasings)",
            counted(
                existing.more_definitions,
                "definition that shares a word",
                "definitions that share a word"
            ),
        );
    }
    text
}

fn push_place(text: &mut String, place: &Place<'_>) {
    let is_package = place
        .definitions
        .first()
        .is_some_and(|documented| documented.definition.file != place.path);
    if is_package {
        let path = if place.path.is_empty() {
            "."
        } else {
            place.path
        };
        let _ = writeln!(text, "package {path}");
    }
    for documented in &place.definitions {
        let Definition {
            file,
            line,
            kind,
            qualified_name,
            signature,
            ..
        } = documented.definition;
        let declared = signature.map_or_else(
            || format!("{} {qualified_name}", kind.label()),
            |signature| {
                let words: Vec<&str> = signature.split_whitespace().collect();
                words.join(" ")
            },
        );
        let _ = writeln!(text, "{file}:{line} {}", echoed(&declared));
        if let Some(summary) = &documented.summary {
            let _ = writeln!(text, "  {}", echoed(summary));
        }
    }
}
