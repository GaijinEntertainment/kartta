//! `read_definitions` of the compact set: the source of definitions by name, and the outline of a file, a section per
//! name. ADR 4.92 holds the rules; this is every case.
//!
//! - **Names.** `names` takes one or a list, [`NAMES`] a call, and a last line names the rest. Each is a name or
//!   `Owner.name`; `Name@path`, the definitions under that file or directory; `Name@path:line` or `:start-end`, the one
//!   that starts on that line; or a file path, with or without a `:line`, that file's outline. `path` narrows the
//!   names without one and alone answers its outline; `language` narrows the lookup of names, not an outline. An
//!   absolute path is read from the repository, and a place the index does not hold answers the nearest held paths.
//! - **A definition.** `path:start-end (family kind qualified-name)`, `path:line` for one on a single line, with
//!   `, test`, `, generated` or `, vendored` after the name, and a note when its file changed size since the build;
//!   then its lines from the doc comment above it, each `<line>\t<text>`, a line past 1,024 bytes cut and marked with
//!   the bytes it lost. Past [`BODY_LINES`] the body stops, and a doc comment that leaves no room for the definition's
//!   first line loses its head on `(<n> lines left out: <a>-<b>)`.
//! - **Namesakes.** `== <name>: <total> definitions`, `, the first 3 shown` past [`SHOWN`]; then [`SHOWN`] definitions,
//!   then up to [`LOCATED`] more by their header line, as many as fit 2,000 bytes, under `the other <n>:` or `<k> of
//!   the other <n>:`.
//! - **The other separator.** A name that selected only with `.` and `::` swapped heads its definitions, one too, with
//!   `== <name> (read as <reading>): <total> definitions`.
//! - **A miss.** `== <name>: no definition`, `in <languages>` under a filter, then why and what it names instead: names
//!   one edit from it, its definitions outside the place or off the line, the several that end with it, or the nearest
//!   names a search finds, each by its header line; `, and no name near it` when there is none.
//! - **An outline.** `== <file> (<family>): <n> definitions`, with `, <k> locals inside functions not listed` for the
//!   variables and constants inside a function or a method; then a line per definition in source order: its lines and
//!   its signature, ` - in <owner>` after it, where the signature spells its name, else its lines, kind and qualified
//!   name, and `: <signature>` when it has one. A file with none answers `the file is empty`, or `not read - <reason>`
//!   for one its language leaves unread, as its crate states it, or that its language found none or could not parse it,
//!   which the graph does not tell apart.
//! - **Kinds left out.** An answer that holds an outline of a file its language reads, or a miss whose name a file of a
//!   searched graph spells, ends with a line for each such graph whose language leaves kinds of definition out, as its
//!   crate states them: `(the <family> graph records no <kinds> - grep for one)`, and for misses `, and a <family>
//!   file spells <name> - grep finds it`. The line stands outside the budget. No line says so of a name under three
//!   bytes, one that ends in a character no word holds, or an index built without its content index, since a search for
//!   it would read every file. The search reads 1,000 files a call at most, for all its names, so a name that more
//!   files may spell, or one after it, can miss its line
//!   ([ADR 4.104](/design-docs/adr/4.104-unrecorded-definitions.md)).
//! - **The budget.** Past [`render::ANSWER_BYTES`], a body or an outline of [`render::WHOLE_BYTES`] or less stays whole
//!   unless the short ones do not fit either, and each other keeps its size's share of what the other lines leave,
//!   ending on `(<n> lines left out: <a>-<b>)` or `(<n> definitions left out, from line <a>)`. A name, a place or a
//!   language is echoed up to [`ECHOED_BYTES`]. An answer that shows a cut line ends with one more line,
//!   outside the budget: that no excerpt shows such a line whole, and that a grep shows up to 1,024 bytes around each
//!   pattern's first match on a line.

mod render;

use std::borrow::Cow;

use kartta::{Definition, Graph, Selector, SourceOptions};
use kartta_fs::{EntryKind, Index};
use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use self::render::{Found, Missed, Section};
use super::{
    Arguments, ECHOED_BYTES, echoed, from_root, from_root_as_written, loaded_upfront, schema,
};
use crate::ToolSet;
use crate::languages::CATALOG;
use crate::paths::{self, Wanted};
use crate::render::{Graphless, read_outline};
use crate::server::{Misses, SOURCE_LINE_BYTES, Selected, Server, selected, selected_definitions};
use crate::state::Indexed;

/// How many names one call answers: each answers up to [`SHOWN`] bodies, and the answer shares one budget.
const NAMES: usize = 10;

/// How many definitions of one name the answer shows in full, nearest first.
const SHOWN: usize = 3;

/// How many definitions of one name past those shown in full the answer names with their place, so a call that
/// names one's path and line reads it; a name with more is narrowed by a path rather than read through a list.
const LOCATED: usize = 20;

/// How many lines of one definition the engine reads: a line takes three bytes of the answer at least, its number, a
/// tab and its break, so a longer body never fits the answer whole.
const BODY_LINES: usize = render::ANSWER_BYTES / 3;

/// The names a call's names are read by: the schema's, and those an agent guesses for them.
const NAME_NAMES: [&str; 7] = [
    "names", "name", "symbols", "symbol", "targets", "of", "query",
];

/// The names a call's path is read by.
const PATH_NAMES: [&str; 6] = ["path", "file", "file_path", "path_prefix", "in", "dir"];

/// The names a call's languages are read by.
const LANGUAGE_NAMES: [&str; 3] = ["language", "languages", "lang"];

/// What a call that names no name and no path answers.
const MISSING: &str =
    "read_definitions needs names: symbol names, Name@path, or a file path for its outline";

#[tool_router(router = read_definitions_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "read_definitions",
        description = "Read the source of functions, methods, types or constants by name, wherever they are \
                       defined, or the outline of a file; several in one call. Lines come as the file holds them, \
                       numbered.",
        input_schema = schema(
            vec![
                (
                    "names",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "Symbol names or Owner.name; Name@path picks a file or directory, \
                                        Name@path:line one definition. A file path answers its outline."
                    })
                ),
                (
                    "path",
                    json!({
                        "type": "string",
                        "description": "File or directory that holds the definitions, when you know it."
                    })
                ),
                (
                    "language",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "Look the names up in this language only, as go, cpp or typescript."
                    })
                ),
            ]
        ),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_read_definitions(&self, arguments: JsonObject) -> Result<String, String> {
        let arguments = Arguments(arguments);
        let root = match self.repository(&arguments) {
            Ok(root) => root,
            Err(line) => return Ok(line),
        };
        let languages: Vec<String> = arguments
            .strings(&LANGUAGE_NAMES)
            .iter()
            .map(|language| echoed(&language.trim().to_lowercase()).into_owned())
            .filter(|language| !language.is_empty())
            .collect();
        if let Err(line) = CATALOG.check(Some(&languages)) {
            return Ok(line);
        }
        let languages = (!languages.is_empty()).then_some(languages);
        let path = arguments
            .string(&PATH_NAMES)
            .map(|path| from_root(&root, &path));
        let mut names: Vec<String> = arguments
            .strings(&NAME_NAMES)
            .into_iter()
            .filter(|name| !name.trim().is_empty())
            .map(|name| read_from(&root, &name))
            .collect();
        let path = match (names.is_empty(), path) {
            (true, Some(path)) => {
                names.push(path);
                None
            }
            (true, None) => return Ok(MISSING.to_owned()),
            (false, path) => path,
        };
        let left_out = names.split_off(names.len().min(NAMES));
        let call = Call {
            languages,
            path,
            names,
            left_out,
        };
        self.compact_answer(root, move |indexed| answer(indexed, &call))
            .await
    }
}

/// What a call asks, read from its arguments: the languages it searches, `None` for every one, the file or directory
/// its names are looked up in, the names it answers, and those past the count it answers.
#[derive(Debug)]
struct Call {
    languages: Option<Vec<String>>,
    path: Option<String>,
    names: Vec<String>,
    left_out: Vec<String>,
}

/// `name` with the path after its `@` read from `root`, or `name` read as a path from `root` when it holds no `@`.
fn read_from(root: &std::path::Path, name: &str) -> String {
    let name = name.trim();
    match name.split_once('@') {
        Some((symbol, place)) if !symbol.is_empty() => {
            format!("{symbol}@{}", from_root(root, place))
        }
        _ => from_root_as_written(root, name),
    }
}

/// What the answer to `call` reads from `indexed`: a section per name, then the line that names those past the count
/// a call answers.
fn answer(indexed: &Indexed, call: &Call) -> String {
    let Call {
        languages,
        path,
        names,
        left_out,
    } = call;
    let languages = languages.as_deref();
    let index = indexed.engine.index();
    let path = match path
        .as_deref()
        .map(|path| held_place(index, path))
        .transpose()
    {
        Ok(path) => path.flatten(),
        Err(line) => return format!("path: {line}"),
    };
    let searched = selected(indexed, languages);
    let names: Vec<Cow<'_, str>> = names
        .iter()
        .map(|name| held_spelling(index, name))
        .collect();
    let misses = Misses::of(indexed);
    let mut sections: Vec<Section<'_>> = names
        .iter()
        .map(|name| Asked::of(index, name, path.as_deref()).find(&misses, &searched))
        .collect();
    let wanted: Vec<Definition<'_>> = sections
        .iter()
        .filter_map(|section| match section {
            Section::Found(found) => Some(found.shown.iter().map(|(_, definition)| *definition)),
            _ => None,
        })
        .flatten()
        .collect();
    let options = SourceOptions::default()
        .max_lines(BODY_LINES)
        .max_line_bytes(SOURCE_LINE_BYTES);
    let mut sources = indexed.engine.sources(&wanted, options).into_iter();
    for section in &mut sections {
        if let Section::Found(found) = section {
            found.sources = sources.by_ref().take(found.shown.len()).collect();
        }
    }
    render::answer(&indexed.engine, &sections, languages, left_out)
}

/// One name of a call, read against the index: the outline of a file, the definitions a name selects in a place, or
/// the line that answers in place of either.
#[derive(Debug)]
enum Asked<'n> {
    Outline(&'n str),
    Named {
        written: &'n str,
        name: &'n str,
        place: Option<String>,
        line: Option<u32>,
    },
    Wrong(String),
}

impl<'n> Asked<'n> {
    /// `written`, read from the root: a file path, or one with a `:line` after it, is its outline; `Name@path`, with a
    /// `:line` or `:start-end` after the path, selects the definitions under that file or directory that start on that
    /// line; any other name selects under `path`.
    fn of(index: &Index, written: &'n str, path: Option<&str>) -> Self {
        let (file, _) = lines_after(written);
        let file = file.trim_end_matches('/');
        match index.entry(file).map(|entry| entry.kind()) {
            Some(EntryKind::Dir) => {
                let written = echoed(written);
                return Self::Wrong(format!(
                    "{written}: a directory - pass it as path, or as Name@{written}, with the names it defines"
                ));
            }
            Some(_) => return Self::Outline(file),
            None => {}
        }
        let Some((name, place)) = written.split_once('@').filter(|(name, _)| !name.is_empty())
        else {
            return Self::Named {
                written,
                name: written,
                place: path.map(str::to_owned),
                line: None,
            };
        };
        let (place, line) = lines_after(place);
        match held_place(index, place) {
            Ok(place) => Self::Named {
                written,
                name,
                place,
                line,
            },
            Err(line) => Self::Wrong(format!("{}: {line}", echoed(written))),
        }
    }

    /// The section this name answers, the sources of its definitions read later for every name at once.
    fn find<'g>(&self, misses: &Misses<'g>, searched: &[(&'g str, &'g Graph)]) -> Section<'g>
    where
        'n: 'g,
    {
        let indexed = misses.indexed;
        match self {
            Self::Wrong(line) => Section::Line(line.clone()),
            Self::Outline(file) => {
                let claimed = indexed.engine.graph_of(file);
                match claimed.and_then(|(family, graph)| {
                    graph.outline(file).map(|definitions| (family, definitions))
                }) {
                    Some((family, definitions)) => read_outline(&indexed.engine, file, definitions)
                        .map_or_else(
                            |why| Section::Line(format!("== {file} ({family}): {why}")),
                            |definitions| Section::Outline {
                                file,
                                family,
                                definitions,
                            },
                        ),
                    None => Section::Graphless {
                        file,
                        why: Graphless::of(
                            &indexed.engine,
                            file,
                            claimed.map(|(family, _)| family),
                        ),
                    },
                }
            }
            Self::Named {
                written,
                name,
                place,
                line,
            } => {
                let selector = Selector::new(name, place.as_deref())
                    .with_line(*line)
                    .with_candidate_limit(LOCATED);
                let Selected {
                    total,
                    shown,
                    others,
                    read_as,
                } = selected_definitions(searched, selector, None, SHOWN);
                if total == 0 {
                    return Section::Missed(Missed {
                        written,
                        place: place.clone(),
                        line: *line,
                        miss: misses.name(searched, selector, |_| true),
                    });
                }
                Section::Found(Found {
                    written,
                    read_as,
                    total,
                    shown: shown
                        .into_iter()
                        .map(|(family, found)| (family, found.definition))
                        .collect(),
                    located: others
                        .into_iter()
                        .map(|(family, found)| (family, found.definition))
                        .collect(),
                    sources: Vec::new(),
                })
            }
        }
    }
}

/// `name` read as [`paths::relative`] reads a path, each `\` as `/` on Windows, where that spelling names an entry
/// the index holds before its `:line`; else `name` as written, which a `\` may qualify as a symbol's name.
fn held_spelling<'n>(index: &Index, name: &'n str) -> Cow<'n, str> {
    match paths::relative(name) {
        Cow::Owned(read)
            if index
                .entry(lines_after(&read).0.trim_end_matches('/'))
                .is_some() =>
        {
            Cow::Owned(read)
        }
        _ => Cow::Borrowed(name),
    }
}

/// The path prefix `place` names: a file's path, a directory's with its closing `/`, or `None` for the root; or the
/// line that says the index holds nothing there, with the paths it holds nearest to it when `place` is short enough to
/// echo whole.
fn held_place(index: &Index, place: &str) -> Result<Option<String>, String> {
    let place = place.trim_end_matches('/');
    if place.is_empty() || place == "." {
        return Ok(None);
    }
    match index.entry(place).map(|entry| entry.kind()) {
        Some(EntryKind::Dir) => Ok(Some(format!("{place}/"))),
        Some(_) => Ok(Some(place.to_owned())),
        None if place.len() > ECHOED_BYTES => {
            Err(format!("nothing is indexed at {}", echoed(place)))
        }
        None => Err(paths::unheld(
            index,
            place,
            Wanted::Prefix,
            ToolSet::Compact,
        )),
    }
}

/// `text` without a `:line` or `:start-end` after it, and the line it names, the start of a range.
fn lines_after(text: &str) -> (&str, Option<u32>) {
    text.rsplit_once(':')
        .and_then(|(before, lines)| {
            let start = lines.split_once('-').map_or(lines, |(start, end)| {
                end.parse::<u32>().ok().map_or("", |_| start)
            });
            Some((before, Some(start.parse::<u32>().ok()?)))
        })
        .unwrap_or((text, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_or_a_range_after_a_path_is_read_off_it_and_a_drive_is_kept() {
        assert_eq!(lines_after("pkg/a.go:12"), ("pkg/a.go", Some(12)));
        assert_eq!(lines_after("pkg/a.go:12-40"), ("pkg/a.go", Some(12)));
        assert_eq!(lines_after("pkg/a.go"), ("pkg/a.go", None));
        assert_eq!(lines_after(r"C:\r\pkg\a.go"), (r"C:\r\pkg\a.go", None));
        assert_eq!(lines_after(r"C:\r\pkg\a.go:7"), (r"C:\r\pkg\a.go", Some(7)));
        assert_eq!(lines_after("Owner::method"), ("Owner::method", None));
        assert_eq!(lines_after("a.go:x-1"), ("a.go:x-1", None));
    }
}
