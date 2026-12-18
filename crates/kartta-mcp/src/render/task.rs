//! The `task_files` answer: the files a task's words rank, each with its matching definitions.

use kartta::TaskFile;

use super::{LIMIT_CUT, empty_languages_note, fixed_cut, kind, lines, named};
use crate::llmxml::Element;

/// How many of a file's matching definitions a `task_files` answer lists.
const TASK_DEFINITIONS: usize = 3;

/// What a `task_files` search found across the graphs it searched.
#[derive(Debug)]
pub(crate) struct Ranked<'g> {
    /// The files listed, each with its family, those outside test code first, each part best first.
    pub(crate) files: Vec<(&'g str, TaskFile<'g>)>,
    /// The files that hold a word the search looked for, before the limit.
    pub(crate) total: usize,
    /// The words the search looked for, stemmed, in the order the task spells them.
    pub(crate) words: Vec<String>,
    /// Of `words`, those no searched graph holds.
    pub(crate) unmatched: Vec<String>,
    /// The task's distinct words past the sixteenth, which the search did not look for.
    pub(crate) dropped_words: usize,
    /// Whether any graph was searched.
    pub(crate) searched: bool,
}

/// The `task_files` answer: a `<file>` per ranked file, a test file marked `role="test"`, each holding up to
/// [`TASK_DEFINITIONS`] of its matching definitions outside test code; or, with no file, why none answers.
pub(crate) fn task_files(languages: Option<&str>, ranked: &Ranked<'_>) -> String {
    let cut = ranked.total > ranked.files.len();
    let element = Element::new("task_files")
        .optional("languages", languages)
        .optional(
            "words",
            (!ranked.words.is_empty()).then(|| ranked.words.join(" ")),
        )
        .attr("total", ranked.total)
        .optional("shown", cut.then_some(ranked.files.len()))
        .flag("truncated", cut)
        .optional(
            "unmatched",
            (!ranked.unmatched.is_empty()).then(|| ranked.unmatched.join(", ")),
        )
        .count("dropped_words", ranked.dropped_words);
    if ranked.files.is_empty() {
        return element.inline(no_files(languages, ranked));
    }
    let files = ranked
        .files
        .iter()
        .map(|(family, file)| ranked_file(family, file));
    element.children(files.chain(cut.then(|| LIMIT_CUT.to_owned())))
}

fn ranked_file(family: &str, file: &TaskFile<'_>) -> String {
    let element = Element::new("file")
        .attr("path", file.path)
        .attr("lang", family)
        .optional("role", file.test.then_some("test"));
    let definitions = &file.definitions;
    if definitions.is_empty() {
        return element.close();
    }
    let cut = definitions.len() > TASK_DEFINITIONS;
    let symbols = definitions.iter().take(TASK_DEFINITIONS).map(|definition| {
        named("symbol", definition)
            .attr("kind", kind(definition.kind))
            .attr("lines", lines(definition))
            .close()
    });
    element
        .attr("total", definitions.len())
        .optional("shown", cut.then_some(TASK_DEFINITIONS))
        .flag("truncated", cut)
        .children(
            symbols
                .chain(cut.then(|| fixed_cut("these symbols", Some("file_outline of the file")))),
        )
}

/// Why a `task_files` answer lists no file.
fn no_files(languages: Option<&str>, ranked: &Ranked<'_>) -> &'static str {
    if let Some(note) = empty_languages_note(languages) {
        return note;
    }
    if !ranked.searched {
        return "no code graph to search - index_stats lists the languages indexed";
    }
    if ranked.words.is_empty() {
        return "no word to look for - each word of the task is under 3 characters or a common English word such as \
                \"the\" or \"for\"; name what the change touches";
    }
    "no file's definitions, path or references hold a word of the task - grep searches the text of every file"
}
