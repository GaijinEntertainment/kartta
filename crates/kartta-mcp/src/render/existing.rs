//! The `find_existing` answer: the places of the code that may already serve a need, each with its best definitions.

use kartta_legend::{Documented, Existing, Place};

use super::{echoed, fixed_cut, flat, kind, named, span};
use crate::llmxml::Element;
use crate::server::MOST_PLACES;

/// What an answer says when no definition shares a word with the phrasings.
pub(crate) const NOTHING_SHARED: &str = "no definition other code can use shares a word with the phrasings - \
                                         describe the need in other words";

/// The `find_existing` answer: a `<place>` per package or file, the best first and vendored code last, each holding its
/// best definitions; or, with no place, that nothing shares a word, and `built`, the languages a filtered build holds.
pub(crate) fn existing(existing: &Existing<'_>, built: Option<&str>) -> String {
    let places = &existing.places;
    let element = Element::new("existing");
    if places.is_empty() {
        return element
            .attr("total", 0)
            .optional("index_languages", built)
            .inline(NOTHING_SHARED);
    }
    let symbols: usize = places.iter().map(|place| place.definitions.len()).sum();
    let cut = existing.more_places > 0;
    let symbols_cut = existing.more_definitions > 0;
    let cut_line = cut.then(|| {
        if places.len() < MOST_PLACES {
            format!("the limit cut this list - a limit up to {MOST_PLACES} lists more")
        } else {
            fixed_cut("this list", None)
        }
    });
    let symbols_line = (existing.more_definitions > existing.more_places).then(|| {
        "a place lists its best symbols alone - file_outline of its files lists the others"
            .to_owned()
    });
    element
        .attr("total", counted(places.len(), existing.more_places))
        .optional("shown", cut.then_some(places.len()))
        .flag("truncated", cut)
        .attr("definitions", counted(symbols, existing.more_definitions))
        .optional("definitions_shown", symbols_cut.then_some(symbols))
        .children(places.iter().map(place).chain(symbols_line).chain(cut_line))
}

/// The count of `shown` records and the `more` left out, which the search counts in part.
fn counted(shown: usize, more: usize) -> String {
    if more == 0 {
        shown.to_string()
    } else {
        format!("at least {}", shown + more)
    }
}

fn place(place: &Place<'_>) -> String {
    let path = if place.path.is_empty() {
        "."
    } else {
        place.path
    };
    Element::new("place")
        .attr("path", path)
        .flag("vendored", place.vendored)
        .children(place.definitions.iter().map(symbol))
}

fn symbol(documented: &Documented<'_>) -> String {
    let definition = &documented.definition;
    named("symbol", definition)
        .attr("kind", kind(definition.kind))
        .attr("loc", span(definition))
        .optional(
            "sig",
            definition
                .signature
                .map(|signature| echoed(&flat(signature)).into_owned()),
        )
        .optional("doc", documented.summary.as_deref().map(echoed))
        .close()
}
