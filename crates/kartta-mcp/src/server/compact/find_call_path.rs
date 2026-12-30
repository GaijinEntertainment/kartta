//! `find_call_path` of the compact set: whether one function reaches another through calls, and through which.

mod render;

use std::path::Path;

use kartta::{Definition, Limits, Selector, SourceOptions, ask_reading, selects_as_callers};
use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use super::{Arguments, echoed, from_root, loaded_upfront, schema};
use crate::ToolSet;
use crate::languages::CATALOG;
use crate::paths::held_prefix;
use crate::render::NameMiss;
use crate::server::{CANDIDATES, Misses, PATH_MAX_SYMBOLS, Server, selected};
use crate::state::Indexed;

/// How many calls long a chain the search looks for: the depth the compact set was measured with in agent runs.
const HOPS: u32 = 12;

/// How many of the calls a miss's walk over `from`'s callees could not follow the engine lists, which the miss reads
/// for the ones that name several definitions: a call into a library, the most of them, hides no chain the graph
/// holds.
const UNFOLLOWED_READ: usize = 500;

/// How many bytes of a calling line a hop shows.
const CALL_LINE_BYTES: usize = 200;

/// The names a call's calling function is read by: the schema's, and those an agent guesses for it.
const FROM_NAMES: [&str; 4] = ["from", "source", "start", "caller"];

/// The names a call's reached function is read by.
const TO_NAMES: [&str; 4] = ["to", "target", "end", "callee"];

/// The names a call's languages are read by.
const LANGUAGE_NAMES: [&str; 3] = ["language", "languages", "lang"];

/// What a call that lacks an end answers.
const MISSING: &str = "find_call_path needs from and to: each a function's name, as main or Service.Greet, or \
                       Name@path, or Name@path:line, to pick one of several definitions";

#[tool_router(router = find_call_path_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "find_call_path",
        description = "Find whether one function reaches another through calls, and the functions and calling \
                       lines on the chain between them.",
        input_schema = schema(
            vec![
                (
                    "from",
                    json!({
                        "type": "string",
                        "description": "The calling function: a name, or Name@path or Name@path:line to pick one \
                                        definition."
                    })
                ),
                (
                    "to",
                    json!({"type": "string", "description": "The function reached: a name, or Name@path."})
                ),
                (
                    "language",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "Only functions of this language, as go, cpp or typescript."
                    })
                ),
            ]
        ),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_find_call_path(&self, arguments: JsonObject) -> Result<String, String> {
        let arguments = Arguments(arguments);
        let root = match self.repository(&arguments) {
            Ok(root) => root,
            Err(line) => return Ok(line),
        };
        let (Some(from), Some(to)) = (
            arguments
                .string(&FROM_NAMES)
                .and_then(|text| End::of(&root, &text)),
            arguments
                .string(&TO_NAMES)
                .and_then(|text| End::of(&root, &text)),
        ) else {
            return Ok(MISSING.to_owned());
        };
        let mut languages = arguments.strings(&LANGUAGE_NAMES);
        for language in &mut languages {
            *language = echoed(&language.trim().to_lowercase()).into_owned();
        }
        languages.retain(|language| !language.is_empty());
        let languages = (!languages.is_empty()).then_some(languages);
        if let Err(line) = CATALOG.check(languages.as_deref()) {
            return Ok(line);
        }
        self.compact_answer(root, move |indexed| {
            answer(indexed, [&from, &to], languages.as_deref()).unwrap_or_else(|line| line)
        })
        .await
    }
}

/// One end of a call path as the call names it: the name, and the file or directory and the line its definition
/// starts on, which pick one of several definitions of the name.
#[derive(Debug)]
struct End {
    name: String,
    path: Option<String>,
    line: Option<u32>,
}

impl End {
    /// The end `text` names, read as `Name`, `Name@path` or `Name@path:line`, a `:start-end` read as its start and the
    /// path read from `root`; `None` for a text that names no function.
    fn of(root: &Path, text: &str) -> Option<Self> {
        let (name, place) = text
            .split_once('@')
            .map_or((text, None), |(name, place)| (name, Some(place)));
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let (path, line) = place.map_or((None, None), |place| {
            let place = place.trim();
            let (path, line) = place
                .rsplit_once(':')
                .and_then(|(path, lines)| Some((path, start_line(lines)?)))
                .map_or((place, None), |(path, line)| (path, Some(line)));
            let path = from_root(root, path);
            ((!path.is_empty()).then_some(path), line)
        });
        Some(Self {
            name: name.to_owned(),
            path,
            line,
        })
    }

    /// The selector of this end, its path read as the index holds it, or the line that says the index holds none.
    fn selector<'e>(&'e self, indexed: &Indexed, end: &str) -> Result<Selector<'e>, String> {
        let prefix = self
            .path
            .as_deref()
            .map(|path| held_prefix(indexed.engine.index(), path, ToolSet::Compact))
            .transpose()
            .map_err(|error| format!("{end} {}: {error}", self.name))?;
        Ok(Selector::new(&self.name, prefix)
            .with_line(self.line)
            .with_candidate_limit(CANDIDATES)
            .ranking_namesakes_together())
    }
}

/// The line a `:line` or `:start-end` names, its start; `None` for any other text and for line 0.
fn start_line(lines: &str) -> Option<u32> {
    let mut bounds = lines.split('-').map(str::parse::<u32>);
    let start = bounds.next()?.ok()?;
    (start > 0 && bounds.all(|bound| bound.is_ok())).then_some(start)
}

/// The answer for the ends `from` and `to` in the graphs `languages` selects, or the line that answers a path the
/// index does not hold.
fn answer(
    indexed: &Indexed,
    [from, to]: [&End; 2],
    languages: Option<&[String]>,
) -> Result<String, String> {
    let written = [from.selector(indexed, "from")?, to.selector(indexed, "to")?];
    let searched = selected(indexed, languages);
    let limits = Limits::new(HOPS)
        .with_max_symbols(PATH_MAX_SYMBOLS)
        .with_unbound(UNFOLLOWED_READ);
    let (paths, [from_read_as, to_read_as]) = ask_reading(
        searched.iter().copied(),
        written,
        |_| true,
        |(family, graph), [from, to]| Some((family, graph.call_path(from, to, limits)?)),
    );
    if !paths.is_empty() {
        let lines: Vec<Vec<render::CallLine>> = paths
            .iter()
            .map(|(_, path)| call_lines(indexed, &path.hops))
            .collect();
        return Ok(render::paths(&paths, &lines));
    }
    let ends = [
        (
            "from",
            written[0].with_name(from_read_as.as_deref().unwrap_or(&from.name)),
        ),
        (
            "to",
            written[1].with_name(to_read_as.as_deref().unwrap_or(&to.name)),
        ),
    ];
    let misses = Misses::of(indexed);
    let missed_ends: Vec<(&str, Selector<'_>, NameMiss<'_>)> = ends
        .into_iter()
        .filter(|&(_, end)| !selects_as_callers(searched.iter().copied(), end))
        .map(|(name, end)| (name, end, misses.name(&searched, end, |_| true)))
        .collect();
    if !missed_ends.is_empty() {
        return Ok(render::missed_ends(&missed_ends));
    }
    let selected_in = ends.map(|(_, end)| {
        searched
            .iter()
            .filter(|&&pair| selects_as_callers(std::iter::once(pair), end))
            .map(|&(family, _)| family)
            .collect::<Vec<_>>()
    });
    Ok(render::apart(&selected_in))
}

/// The calling line of each hop, read from its file now, as long as [`CALL_LINE_BYTES`] lets through.
fn call_lines(indexed: &Indexed, hops: &[kartta::Reached<'_>]) -> Vec<render::CallLine> {
    let at_call: Vec<Definition<'_>> = hops
        .iter()
        .map(|hop| {
            let mut at = hop.symbol;
            at.line = hop.line;
            at.end_line = hop.line;
            at
        })
        .collect();
    let options = SourceOptions::default()
        .max_lines(1)
        .max_line_bytes(CALL_LINE_BYTES);
    indexed
        .engine
        .sources(&at_call, options)
        .into_iter()
        .map(|read| match read {
            Ok(source) if source.resized => Err("the file changed since it was indexed".to_owned()),
            Ok(source) if source.lines == 0 => Err("the file now ends before this line".to_owned()),
            Ok(source) => Ok((
                source.text.trim().to_owned(),
                source.cut_lines.first().map_or(0, |cut| cut.bytes),
            )),
            Err(error) => Err(format!("unreadable: {error}")),
        })
        .collect()
}
