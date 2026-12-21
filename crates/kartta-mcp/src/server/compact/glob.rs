//! `glob` of the compact set: files by glob or by name, and the entries of a directory, a section per pattern.

mod render;

use std::path::Path;

use kartta_fs::{
    Capped, EntryKind, Filter, FuzzyMatches, FuzzyOptions, GlobOptions, Index, ListError,
    ListOptions, Listing,
};
use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use super::{Arguments, from_root, from_root_as_written, left_out_line, loaded_upfront, schema};
use crate::ToolSet;
use crate::paths::{self, GLOB_CHARACTERS, Wanted};
use crate::server::Server;

/// How many paths a glob lists, in path order.
const GLOBBED: usize = 150;

/// How many paths a file name lists, best first.
const NAMED: usize = 30;

/// How many entries a directory lists.
const LISTED: usize = 199;

/// How many patterns one call answers: each section holds up to 6,000 bytes of records, and a client moves a tool
/// result past 50,000 characters out of the agent's context.
const PATTERNS: usize = 8;

/// The names a call's patterns are read by: the schema's, and those an agent guesses for them.
const PATTERN_NAMES: [&str; 7] = [
    "pattern", "patterns", "globs", "glob", "files", "name", "query",
];

/// The names a call's directory is read by.
const PATH_NAMES: [&str; 3] = ["path", "in", "dir"];

/// What a call that names no pattern and no directory answers.
const MISSING: &str = "glob needs pattern, globs as **/*.ts, file names or a directory ending in / to list, or path \
                       alone, a directory to list";

#[tool_router(router = glob_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "glob",
        description = "Find files by glob or name, or list a directory, in place of shell find or ls; several \
                       patterns in one call.",
        input_schema = schema(
            vec![
                (
                    "pattern",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "Globs as **/*Store.ts or src/*/ for directories, file names, or a directory \
                                        ending in / to list; path alone lists it."
                    })
                ),
                (
                    "path",
                    json!({
                        "type": "string",
                        "description": "Directory the globs are relative to, or alone the one to list."
                    })
                ),
            ]
        ),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_glob(&self, arguments: JsonObject) -> Result<String, String> {
        let arguments = Arguments(arguments);
        let root = match self.repository(&arguments) {
            Ok(root) => root,
            Err(line) => return Ok(line),
        };
        let path = arguments.string(&PATH_NAMES);
        let base = path
            .as_ref()
            .map(|path| from_root(&root, path).trim_end_matches('/').to_owned())
            .filter(|base| !base.is_empty() && base != ".");
        let mut patterns = arguments.strings(&PATTERN_NAMES);
        patterns.retain(|pattern| !pattern.trim().is_empty());
        if patterns.is_empty() {
            match (&base, &path) {
                (Some(base), _) => patterns.push(format!("{base}/")),
                (None, Some(_)) => patterns.push("./".to_owned()),
                (None, None) => return Ok(MISSING.to_owned()),
            }
        }
        let left_out = patterns.split_off(patterns.len().min(PATTERNS));
        let asked: Vec<Asked> = patterns
            .into_iter()
            .map(|pattern| Asked::of(&root, base.as_deref(), pattern))
            .collect();
        self.compact_answer(root, move |indexed| {
            let index = indexed.engine.index();
            let mut answer = String::new();
            for asked in &asked {
                if !answer.is_empty() {
                    answer.push_str("\n\n");
                }
                render::section(&mut answer, index, &asked.pattern, &asked.find(index));
            }
            if let Some(line) = left_out_line(&left_out, "pattern", "patterns") {
                answer.push_str("\n\n");
                answer.push_str(&line);
            }
            answer
        })
        .await
    }
}

/// One pattern of a call: as the call wrote it, and what the index is asked for it.
#[derive(Debug)]
struct Asked {
    pattern: String,
    sought: Sought,
}

/// What a pattern asks the index for, each spelled from the root.
#[derive(Debug)]
enum Sought {
    /// The entries of a directory: a pattern that ends in `/`, or `.` for the root.
    Dir(String),
    /// The directories a glob selects: a pattern with a glob character that ends in `/`, kept with its `/`.
    Dirs(String),
    /// The files a glob selects: any other pattern with a glob character.
    Glob(String),
    /// The files whose paths match a name, ranked: any other pattern.
    Name(String),
}

/// What the index answered for one pattern.
enum Found<'i> {
    Globbed(Capped<'i>),
    /// The positions of the first [`GLOBBED`] directories a glob selects, in path order, and how many it selects.
    Dirs(Vec<usize>, usize),
    Named(FuzzyMatches<'i>),
    Listed(Listing<'i>),
    /// Why the pattern asked nothing the index answers.
    Wrong(String),
}

impl Asked {
    /// The pattern `pattern` of a call about `root`, read under the call's directory `base` where it is a glob or a
    /// directory that is not `base` or below it already; `.` or `./` under `base` is `base` itself. A glob is read as
    /// written, its `\` the escape of the glob dialect, and any other pattern as a path.
    fn of(root: &Path, base: Option<&str>, pattern: String) -> Self {
        let mut path = if pattern.contains(GLOB_CHARACTERS) {
            from_root_as_written(root, &pattern)
        } else {
            from_root(root, &pattern)
        };
        if let Some(base) = base {
            if matches!(pattern.trim(), "." | "./") {
                path = format!("{base}/");
            } else if path != base
                && !path.starts_with(&format!("{base}/"))
                && (path.ends_with('/') || path.contains(GLOB_CHARACTERS))
            {
                path = format!("{base}/{path}");
            }
        }
        let sought = if path.ends_with('/') && path.contains(GLOB_CHARACTERS) {
            Sought::Dirs(path)
        } else if path.is_empty() || path == "." || path.ends_with('/') {
            Sought::Dir(match path.trim_end_matches('/') {
                "." => String::new(),
                dir => dir.to_owned(),
            })
        } else if path.contains(GLOB_CHARACTERS) {
            Sought::Glob(path)
        } else {
            Sought::Name(path)
        };
        Self { pattern, sought }
    }

    /// What `index` answers for this pattern, by the one engine query the pattern asks.
    fn find<'i>(&self, index: &'i Index) -> Found<'i> {
        match &self.sought {
            Sought::Dir(dir) => {
                let options = ListOptions::default().depth(1).limit(LISTED);
                match index.list(dir, &options) {
                    Ok(listing) => Found::Listed(listing),
                    Err(ListError::NotFound { .. }) => {
                        Found::Wrong(paths::unheld(index, dir, Wanted::Dir, ToolSet::Compact))
                    }
                    Err(error) => Found::Wrong(error.to_string()),
                }
            }
            Sought::Dirs(glob) => match Filter::new([glob]) {
                Ok(filter) => directories(index, &filter),
                Err(error) => Found::Wrong(error.to_string()),
            },
            Sought::Glob(glob) => match Filter::new([glob]) {
                Ok(filter) => {
                    Found::Globbed(index.glob(&filter, &GlobOptions::default().limit(GLOBBED)))
                }
                Err(error) => Found::Wrong(error.to_string()),
            },
            Sought::Name(name) => {
                Found::Named(index.fuzzy(name, &FuzzyOptions::default().limit(NAMED)))
            }
        }
    }
}

/// The directories `filter` selects in `index`, each matched as its path followed by `/`, so a glob that ends in `/`
/// reads as written: `*/` selects the directories at the root and `**/test/` every `test` directory.
fn directories<'i>(index: &Index, filter: &Filter) -> Found<'i> {
    let mut paths = index.paths();
    let mut dir = String::new();
    let mut shown = Vec::new();
    let mut matched = 0;
    for at in 0..index.len() {
        if index.kind_at(at) != EntryKind::Dir {
            continue;
        }
        dir.clear();
        dir.push_str(paths.get(at));
        dir.push('/');
        if filter.matches(&dir) {
            if shown.len() < GLOBBED {
                shown.push(at);
            }
            matched += 1;
        }
    }
    Found::Dirs(shown, matched)
}
