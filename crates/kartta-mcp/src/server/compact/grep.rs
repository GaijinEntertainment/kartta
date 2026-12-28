//! `grep` of the compact set: regex search of file contents, a section per pattern, each matched line as the file holds
//! it under its line number and the definition that holds it. [ADR 4.92](/design-docs/adr/4.92-compact-tool-answers.md)
//! states why; this is the whole answer.
//!
//! - **Sections.** One per pattern, 8 at most, and a last line names the patterns past them. A section that matched
//!   opens `== <pattern>: <n> lines in <m> files`, or `== <pattern>: <m> files` where it lists the files alone, the
//!   pattern cut to its first 200 bytes, `the first` before the count where the limit stopped the search, and `,
//!   matched without its quotes` after the pattern where no line holds the pattern's own quotes and the text inside
//!   them matched. Each matched file follows in path order, a blank line before it: its path once, then its lines as
//!   the file holds them, `N:` a match and `N-` context, a line past 1,024 bytes cut with the bytes it left out marked,
//!   and `--` between runs that do not touch where context is shown. A run of matches is headed by the definition that
//!   holds it, `in <qualified name> (<lines>)`, `in no named definition` where none does after one did, and no line for
//!   a match on its definition's own first line. A file a graph holds that no longer has the size the index read is
//!   marked `(changed since indexed)` after its path, from a stat of each such file written, since the definitions
//!   named over its lines are those the build recorded; an answer that shows the mark ends with a line, outside the
//!   budget, that says so and names `index_stats` with `root` and `refresh: true`. An edit that keeps the size goes
//!   unseen. A section that matched nothing reads `no line matches`, and one whose pattern the engine does not read
//!   names why. `files_with_matches` lists each file's path alone in place of its lines, its search ended at its first
//!   match, unmarked, since it names no definition.
//! - **Arguments.** Each is read by the names an agent guesses: `pattern` (`patterns`, `query`, `regex`), `path`
//!   (`in`, `dir`, `file`), `glob` (`globs`, `include`), `type` as an extension, `context` (`context_lines`,
//!   `-C`), `limit` (`max_results`, `head_limit`), `-i` or `case_insensitive`, and `output_mode`. `path` is a
//!   directory or a file, and a glob where it holds a glob character. A glob is read under a directory path, as
//!   `<path>/**/<glob>` without a `/` and `<path>/<glob>` with one unless it repeats the path; one led by `!` leaves
//!   files out, and one that names a directory selects its files. No default excludes apply. `context` is 0 a side by
//!   default and 20 at most; `limit` is 300 matching lines a pattern by default, files where the files are listed
//!   alone, and 2,000 at most, and a search it stops counts the files it left unsearched, and that they are the only
//!   other files that can match, besides the files over 4 MiB or unreadable it did not read: where the content index
//!   narrowed the search, as of the content the build read.
//! - **No file to search.** A path the index does not hold answers the nearest paths, a shell extended glob such as
//!   `!(...)` answers how to leave files out, and a path and glob that select no file answer what the globs select
//!   without the path: each one line alone.
//! - **Budget.** Sections are written whole while the answer fits 5,000 bytes. Past it, a section that needs less than
//!   an even split of what is left takes its size and the others split the rest, so the shares never pass the budget,
//!   which `KARTTA_COMPACT_GREP_BUDGET` sets to 600 bytes at least; no section is written past the budget to learn that
//!   it needs a cut. A cut section shows 6 matching lines a file and counts the rest, the first file fewer, then fewer
//!   context lines, where they do not fit, but always one, or each file's path alone where the files are listed alone;
//!   writes files in path order while they fit; and names the files it left out, with their counts unless the files are
//!   listed alone, a directory's run of them under it once, as far as its share allows. Each
//!   section keeps its header, the pattern cut at 200 bytes, its first file's path whole and that file's first matching
//!   line, up to 1,024 bytes, so a section can pass its share by those bytes, which only a budget set far below 5,000
//!   makes likely. One last line counts the files no search read:
//!   binary, symlinks, over 4 MiB, unreadable, or left by a cancellation; the line for patterns past 8 follows it, and
//!   the budget holds both. An answer that shows a cut line ends with one more, outside the budget: that no excerpt
//!   shows such a line whole, and that a grep shows up to 1,024 bytes around each pattern's first match on a line.

mod render;

use std::path::Path;

use kartta::CancelToken;
use kartta_fs::{
    Case, EntryKind, Filter, GlobOptions, GrepOptions, Index, Matches, PatternError, Patterns,
};
use rmcp::model::JsonObject;
use rmcp::service::RequestContext;
use rmcp::{RoleServer, tool, tool_router};
use serde_json::{Value, json};

use super::{
    Arguments, counted, from_root, from_root_as_written, left_out_line, loaded_upfront, schema,
};
use crate::ToolSet;
use crate::paths::{self, GLOB_CHARACTERS, Wanted};
use crate::server::{GREP_FILE_BYTES, GREP_LINE_BYTES, Server, escaped, stop_on};
use crate::state::Indexed;

/// How many context lines a side a call that names none shows. `KARTTA_COMPACT_GREP_CONTEXT` replaces it, an
/// experiment's setting.
const CONTEXT: usize = 0;

/// The most context lines a side a call shows.
const MOST_CONTEXT: usize = 20;

/// How many matching lines a pattern lists when the call names no limit.
const LIMIT: usize = 300;

/// The most matching lines a pattern lists, whatever the call's limit.
const MOST_LIMIT: usize = 2000;

/// How many patterns one call answers: each is a search of its own.
const PATTERNS: usize = 8;

/// The names a call's patterns are read by: the schema's, and those an agent guesses for them.
const PATTERN_NAMES: [&str; 5] = ["pattern", "patterns", "queries", "query", "regex"];

/// The names a call's directory or file is read by.
const PATH_NAMES: [&str; 4] = ["path", "in", "dir", "file"];

/// The names a call's globs are read by.
const GLOB_NAMES: [&str; 4] = ["glob", "globs", "include", "includes"];

/// The names a call's file types are read by, each an extension, as `ts`.
const TYPE_NAMES: [&str; 1] = ["type"];

/// The names a call's context lines are read by.
const CONTEXT_NAMES: [&str; 3] = ["context", "context_lines", "-C"];

/// The names a call's limit is read by.
const LIMIT_NAMES: [&str; 3] = ["limit", "max_results", "head_limit"];

/// The names that ask a search to fold case.
const CASE_NAMES: [&str; 3] = ["-i", "case_insensitive", "ignore_case"];

/// The output modes that list the matched files alone.
const FILE_MODES: [&str; 3] = ["files_with_matches", "files", "count"];

/// The glob forms of the shell's extended globs, which the engine's glob dialect does not read.
const EXTENDED_GLOBS: [&str; 5] = ["!(", "@(", "+(", "*(", "?("];

/// What a call that names no pattern answers.
const MISSING: &str = "grep needs pattern, one regex or a list of them";

#[tool_router(router = grep_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "grep",
        description = "Search file contents by regex, in place of shell grep or rg; several patterns in one call. Each \
                       matched line is the file's own, under its line number, headed by the definition it sits in.",
        input_schema = schema(
            vec![
                (
                    "pattern",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "One regex, or a list of them, each answered in its own section."
                    })
                ),
                ("path", json!({"type": "string", "description": "Directory or file to search in."})),
                (
                    "glob",
                    json!({
                        "type": "string",
                        "description": "Glob the files must match, as **/*.ts; one led by ! leaves files out."
                    })
                ),
                (
                    "context",
                    json!({
                        "type": "integer",
                        "description": format!(
                            "Lines of context around each hit: {} by default, up to {MOST_CONTEXT}.",
                            default_context()
                        )
                    })
                ),
                (
                    "limit",
                    json!({
                        "type": "integer",
                        "description": format!(
                            "Most matching lines a pattern lists, files with files_with_matches: {LIMIT} by default, \
                             up to {MOST_LIMIT}."
                        )
                    })
                ),
                (
                    "output_mode",
                    json!({
                        "type": "string",
                        "enum": ["content", "files_with_matches"],
                        "description": "content (default) shows the lines; files_with_matches the paths alone."
                    })
                ),
            ]
        ),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_grep(
        &self,
        arguments: JsonObject,
        request: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        let arguments = Arguments(arguments);
        let root = match self.repository(&arguments) {
            Ok(root) => root,
            Err(line) => return Ok(line),
        };
        let Some(asked) = Asked::of(&root, &arguments) else {
            return Ok(MISSING.to_owned());
        };
        stop_on(request.ct.cancelled(), |cancel| {
            self.compact_answer(root, move |indexed| asked.answer(indexed, &cancel))
        })
        .await
    }
}

/// What a call asks, read from its arguments.
#[derive(Debug)]
struct Asked {
    patterns: Vec<String>,
    /// The patterns the call named past [`PATTERNS`].
    left_out: Vec<String>,
    /// The directory or file to search, spelled from the root.
    path: Option<String>,
    globs: Vec<String>,
    case: Case,
    shape: render::Shape,
}

/// What one pattern found.
enum Found<'i> {
    /// The lines of the pattern as the call wrote it.
    Matched(Matches<'i>),
    /// The lines of what the pattern's own quotes enclose, since no line holds the quotes.
    Unquoted(Matches<'i>),
    /// Why the pattern asked nothing the engine searches.
    Wrong(String),
}

impl Asked {
    /// The call `arguments` makes about `root`, or `None` when it names no pattern.
    fn of(root: &Path, arguments: &Arguments) -> Option<Self> {
        let mut patterns = arguments.strings(&PATTERN_NAMES);
        patterns.retain(|pattern| !pattern.trim().is_empty());
        if patterns.is_empty() {
            return None;
        }
        let left_out = patterns.split_off(patterns.len().min(PATTERNS));
        let path = arguments
            .string(&PATH_NAMES)
            .map(|path| {
                let read = if path.contains(GLOB_CHARACTERS) {
                    from_root_as_written(root, &path)
                } else {
                    from_root(root, &path)
                };
                read.trim_end_matches('/').to_owned()
            })
            .filter(|path| !path.is_empty() && path != ".");
        let mut globs: Vec<String> = arguments
            .strings(&GLOB_NAMES)
            .iter()
            .flat_map(|globs| outside_braces(globs))
            .collect();
        let types = arguments.strings(&TYPE_NAMES);
        globs.extend(
            (types.iter().flat_map(|types| outside_braces(types))).map(|kind| {
                format!(
                    "*.{}",
                    kind.trim_start_matches("*.").trim_start_matches('.')
                )
            }),
        );
        let case = if CASE_NAMES.iter().any(|name| flag(arguments, name)) {
            Case::Insensitive
        } else {
            Case::Sensitive
        };
        let files_only = (arguments.string(&["output_mode"]))
            .is_some_and(|mode| FILE_MODES.contains(&mode.trim()));
        let shape = render::Shape {
            context: number(arguments, &CONTEXT_NAMES)
                .unwrap_or_else(default_context)
                .min(MOST_CONTEXT),
            limit: number(arguments, &LIMIT_NAMES)
                .filter(|&limit| limit > 0)
                .unwrap_or(LIMIT)
                .min(MOST_LIMIT),
            budget: setting("KARTTA_COMPACT_GREP_BUDGET", render::BUDGET).max(render::FLOOR),
            files_only,
        };
        Some(Self {
            patterns,
            left_out,
            path,
            globs,
            case,
            shape,
        })
    }

    /// The answer `indexed` gives this call: the section of each pattern, each answered apart by one search of them
    /// all, or the one line that says why the call's path and globs select no file to search.
    fn answer(&self, indexed: &Indexed, cancel: &CancelToken) -> String {
        let index = indexed.engine.index();
        let scope = match Scope::of(index, self.path.as_deref(), &self.globs) {
            Ok(scope) => scope,
            Err(line) => return line,
        };
        let context = if self.shape.files_only {
            0
        } else {
            self.shape.context
        };
        let mut options = GrepOptions::default()
            .context(context)
            .limit(self.shape.limit)
            .max_line_bytes(GREP_LINE_BYTES)
            .max_file_bytes(GREP_FILE_BYTES)
            .cancel(cancel);
        if self.shape.files_only {
            options = options.first_match();
        }
        if let Some(includes) = &scope.includes {
            options = options.filter(includes);
        }
        if let Some(excludes) = &scope.excludes {
            options = options.exclude(excludes);
        }
        let found = search(index, &self.patterns, self.case, &options);
        let selected_none = found.iter().find_map(|(_, one)| match one {
            Found::Matched(matches) if matches.candidates() == 0 => Some(matches),
            _ => None,
        });
        if let Some(matches) = selected_none {
            return scope.selects_nothing(index, matches);
        }
        let left_out = left_out_line(&self.left_out, "pattern", "patterns")
            .map_or_else(String::new, |line| format!("\n\n{line}"));
        render::answer(&indexed.engine, &found, &self.shape, &left_out)
    }
}

/// What `index` finds for each of `patterns`, from one search of them all: its lines, or, where a pattern holds a pair
/// of quotes around the rest and no line holds them, the lines of what they enclose when some line holds that, from
/// one more search of those patterns alone.
fn search<'p, 'i>(
    index: &'i Index,
    patterns: &'p [String],
    case: Case,
    options: &GrepOptions<'_>,
) -> Vec<(&'p str, Found<'i>)> {
    let mut sets = Vec::with_capacity(patterns.len());
    let reads: Vec<Result<(), String>> = patterns
        .iter()
        .map(|pattern| regex(pattern, case).map(|set| sets.push(set)))
        .collect();
    let mut answers = index.grep_each(&sets, options).into_iter();
    let mut found: Vec<(&str, Found<'_>)> = patterns
        .iter()
        .zip(reads)
        .filter_map(|(pattern, read)| {
            let one = match read {
                Ok(()) => Found::Matched(answers.next()?),
                Err(line) => Found::Wrong(line),
            };
            Some((pattern.as_str(), one))
        })
        .collect();
    unquote(index, &mut found, case, options);
    found
}

/// Reads each pattern of `found` that matched no line and holds a pair of its own quotes without them, in one search,
/// and keeps what that finds where it finds a line.
fn unquote<'i>(
    index: &'i Index,
    found: &mut [(&str, Found<'i>)],
    case: Case,
    options: &GrepOptions<'_>,
) {
    let mut sets = Vec::new();
    let mut quoted = Vec::new();
    for (at, (pattern, one)) in found.iter().enumerate() {
        if let Found::Matched(matches) = one
            && matches.lines() == 0
            && let Some(inner) = unquoted(pattern)
            && let Ok(set) = Patterns::new([inner], case)
        {
            sets.push(set);
            quoted.push(at);
        }
    }
    for (at, again) in quoted.into_iter().zip(index.grep_each(&sets, options)) {
        if again.lines() > 0 {
            found[at].1 = Found::Unquoted(again);
        }
    }
}

/// `pattern` compiled alone, or the line that says why the engine does not read it.
fn regex(pattern: &str, case: Case) -> Result<Patterns, String> {
    Patterns::new([pattern], case).map_err(|error| match error {
        PatternError::Pattern { reason, .. } => format!("not a regex the engine reads: {reason}"),
        error => error.to_string(),
    })
}

/// What `pattern` holds between a pair of its own quotes, `"`, `'` or a backtick, around the whole of it.
fn unquoted(pattern: &str) -> Option<&str> {
    let quote = pattern
        .chars()
        .next()
        .filter(|first| ['"', '\'', '`'].contains(first))?;
    pattern
        .strip_prefix(quote)?
        .strip_suffix(quote)
        .filter(|inner| !inner.is_empty())
}

/// The files a call searches: those its globs and path select, and those its `!` globs leave out.
#[derive(Debug)]
struct Scope {
    includes: Option<Filter>,
    excludes: Option<Filter>,
    /// The path and globs as the call named them, for the line that says they select nothing.
    named: String,
    /// The globs that select files, read from the root, for the line that says what they select without the path.
    globs: Vec<String>,
}

/// Where a call's globs are read from.
#[derive(Debug, Clone, Copy)]
enum Base<'p> {
    Root,
    Dir(&'p str),
    File(&'p str),
}

impl Scope {
    /// The files `path` and `globs` select in `index`, or the line that says why they cannot: a path the index does
    /// not hold, a glob of a form the engine does not read, or a file the globs do not select.
    ///
    /// A path that holds a glob character is a glob. A glob led by `!` leaves out what it matches. Each glob is read
    /// under a directory path, as `<path>/**/<glob>` where it holds no `/` and as `<path>/<glob>` where it does and
    /// does not repeat the path, and a glob that names a directory the index holds selects the files below it.
    fn of(index: &Index, path: Option<&str>, globs: &[String]) -> Result<Self, String> {
        let mut asked: Vec<&str> = globs.iter().map(String::as_str).collect();
        let path = path.filter(|path| {
            let glob = path.contains(GLOB_CHARACTERS);
            if glob {
                asked.push(path);
            }
            !glob
        });
        let base = match path {
            None => Base::Root,
            Some(path) => match index.entry(path).map(|entry| entry.kind()) {
                None => {
                    return Err(format!(
                        "path: {}",
                        paths::unheld(index, path, Wanted::Dir, ToolSet::Compact)
                    ));
                }
                Some(EntryKind::Dir) => Base::Dir(path),
                Some(_) => Base::File(path),
            },
        };
        let named = named(path, &asked);
        let mut selecting = Vec::new();
        let mut leaving = Vec::new();
        for glob in asked {
            if let Some(form) = EXTENDED_GLOBS.iter().find(|form| glob.contains(*form)) {
                return Err(format!(
                    "glob {glob:?}: the {form}..) form is a shell's extended glob, which grep does not read - pass the \
                     files to leave out as a glob led by !, as !**/*_test.go"
                ));
            }
            match glob.strip_prefix('!') {
                Some(left) => leaving.push(below_directory(index, left)),
                None => selecting.push(below_directory(index, glob)),
            }
        }
        let excludes = match base {
            Base::Dir(dir) => compiled(
                &leaving
                    .iter()
                    .map(|glob| under(dir, glob))
                    .collect::<Vec<_>>(),
            )?,
            Base::Root | Base::File(_) => compiled(&leaving)?,
        };
        let includes = match base {
            Base::Root => compiled(&selecting)?,
            Base::Dir(dir) if selecting.is_empty() => compiled(&[format!("{}/**", literal(dir))])?,
            Base::Dir(dir) => {
                let under: Vec<String> = selecting.iter().map(|glob| under(dir, glob)).collect();
                compiled(&under)?
            }
            Base::File(file) => {
                if let Some(filter) = compiled(&selecting)?
                    && !filter.matches(file)
                {
                    return Err(format!(
                        "{named} selects no file - the glob does not select the file path names"
                    ));
                }
                compiled(&[literal(file)])?
            }
        };
        Ok(Self {
            includes,
            excludes,
            named,
            globs: selecting,
        })
    }

    /// The line a call answers when its path and globs select no file to search, `matches` being what the first
    /// pattern's search found: that they select only symlinks, that every file they select is left out, both, or what
    /// the globs select without the path.
    fn selects_nothing(&self, index: &Index, matches: &Matches<'_>) -> String {
        let named = &self.named;
        if matches.symlinks() > 0 && matches.excluded() > 0 {
            return format!(
                "{named} selects only symlinks, which grep does not read through, and files the globs led by ! leave \
                 out ({}) - name the files the symlinks point at",
                counted(matches.excluded(), "file", "files")
            );
        }
        if matches.symlinks() > 0 {
            return format!(
                "{named} selects only symlinks, which grep does not read through - name the files they point at"
            );
        }
        if matches.excluded() > 0 {
            return format!(
                "{named} selects only files the globs led by ! leave out ({})",
                counted(matches.excluded(), "file", "files")
            );
        }
        let Some(alone) = (!self.globs.is_empty())
            .then(|| compiled(&self.globs))
            .and_then(Result::ok)
            .flatten()
        else {
            return format!("{named} selects no indexed file");
        };
        let globbed = index.glob(&alone, &GlobOptions::default().limit(1));
        let mut paths = index.paths();
        match globbed.items().first() {
            Some(&first) => format!(
                "{named} selects no indexed file - without the path, the globs select {}, as {}",
                counted(globbed.matched(), "file", "files"),
                paths.get(first)
            ),
            None => format!(
                "{named} selects no indexed file - the globs select none anywhere in the repository"
            ),
        }
    }
}

/// `glob`, or the files below it where it holds no glob character and names a directory the index holds.
fn below_directory(index: &Index, glob: &str) -> String {
    let glob = glob.trim_end_matches('/');
    let directory = !glob.contains(GLOB_CHARACTERS)
        && index
            .entry(glob)
            .is_some_and(|entry| entry.kind() == EntryKind::Dir);
    if directory {
        format!("{}/**", literal(glob))
    } else {
        glob.to_owned()
    }
}

/// `glob` read under the directory `dir`: as it is where it already starts with `dir`, below `dir` where it holds a
/// `/`, and at any depth below `dir` where it holds none.
fn under(dir: &str, glob: &str) -> String {
    let dir_glob = literal(dir);
    if glob.starts_with(&format!("{dir_glob}/")) {
        glob.to_owned()
    } else if glob.contains('/') {
        format!("{dir_glob}/{glob}")
    } else {
        format!("{dir_glob}/**/{glob}")
    }
}

/// `path` as a glob that matches it alone, each character the glob dialect reads otherwise escaped.
fn literal(path: &str) -> String {
    let mut glob = String::with_capacity(path.len());
    for character in path.chars() {
        if escaped(character) {
            glob.push('\\');
        }
        glob.push(character);
    }
    glob
}

/// The filter of `globs`, `None` for none, or the line that names the glob the engine does not read.
fn compiled(globs: &[String]) -> Result<Option<Filter>, String> {
    if globs.is_empty() {
        return Ok(None);
    }
    Filter::new(globs)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// The path and globs a call names, as the line that says they select nothing names them.
fn named(path: Option<&str>, globs: &[&str]) -> String {
    let quoted: Vec<String> = globs.iter().map(|glob| format!("{glob:?}")).collect();
    match (path, quoted.is_empty()) {
        (Some(path), true) => format!("path {path:?}"),
        (Some(path), false) => format!("path {path:?} with glob {}", quoted.join(", ")),
        (None, _) => format!("glob {}", quoted.join(", ")),
    }
}

/// The globs `text` holds, separated by commas or white space outside braces, so `*.{ts,tsx}` stays one glob.
fn outside_braces(text: &str) -> Vec<String> {
    let mut globs = Vec::new();
    let mut glob = String::new();
    let mut depth = 0_usize;
    for character in text.chars() {
        match character {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' | ' ' | '\t' | '\n' if depth == 0 => {
                if !glob.is_empty() {
                    globs.push(std::mem::take(&mut glob));
                }
                continue;
            }
            _ => {}
        }
        glob.push(character);
    }
    if !glob.is_empty() {
        globs.push(glob);
    }
    globs
}

/// The first whole number an argument of `names` holds, as a number or as a string that spells one.
pub(super) fn number(arguments: &Arguments, names: &[&str]) -> Option<usize> {
    names.iter().find_map(|name| match arguments.0.get(*name)? {
        Value::Number(number) => number
            .as_u64()
            .and_then(|number| usize::try_from(number).ok()),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    })
}

/// Whether the argument `name` is `true`, as a boolean or as a string.
fn flag(arguments: &Arguments, name: &str) -> bool {
    match arguments.0.get(name) {
        Some(Value::Bool(set)) => *set,
        Some(Value::String(text)) => text.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// How many context lines a side a call that names none shows: [`CONTEXT`], or what `KARTTA_COMPACT_GREP_CONTEXT`
/// sets, [`MOST_CONTEXT`] at most.
fn default_context() -> usize {
    setting("KARTTA_COMPACT_GREP_CONTEXT", CONTEXT).min(MOST_CONTEXT)
}

/// The whole number the environment variable `name` spells, or `default` where it is unset or spells none.
fn setting(name: &str, default: usize) -> usize {
    read_setting(std::env::var(name).ok().as_deref(), default)
}

/// The whole number `value` spells, or `default` where there is no value or it spells none.
fn read_setting(value: Option<&str>, default: usize) -> usize {
    value
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_split_on_commas_and_spaces_outside_braces() {
        assert_eq!(
            outside_braces("*.ts, *.{js,jsx} src/**"),
            ["*.ts", "*.{js,jsx}", "src/**"]
        );
        assert_eq!(outside_braces(" "), Vec::<String>::new());
    }

    #[test]
    fn a_glob_is_read_under_a_directory_unless_it_repeats_it() {
        assert_eq!(under("src", "*.rs"), "src/**/*.rs");
        assert_eq!(under("src", "app/*.rs"), "src/app/*.rs");
        assert_eq!(under("src", "src/**/*.rs"), "src/**/*.rs");
        assert_eq!(under("[id]", "*.ts"), "\\[id\\]/**/*.ts");
    }

    #[test]
    fn a_pattern_in_its_own_quotes_is_read_without_them() {
        assert_eq!(unquoted("\"fn main\""), Some("fn main"));
        assert_eq!(unquoted("'x'"), Some("x"));
        assert_eq!(unquoted("\"x'"), None);
        assert_eq!(unquoted("\"\""), None);
        assert_eq!(unquoted("x"), None);
    }

    #[test]
    fn a_setting_reads_a_whole_number_and_keeps_the_default_otherwise() {
        assert_eq!(read_setting(Some(" 0 "), 1), 0);
        assert_eq!(read_setting(Some("lots"), 1), 1);
        assert_eq!(read_setting(None, 4000), 4000);
    }
}
