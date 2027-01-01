//! `find_usages` of the compact set: the places that use a symbol, a file's definitions, or the definitions a span of
//! lines holds, each with its line where the graph records one, a section per subject. The rules that keep this form
//! are in [ADR 4.103](/design-docs/adr/4.103-compact-find-usages.md), and for `depth` in
//! [ADR 4.106](/design-docs/adr/4.106-compact-usages-depth.md); this documents every case.
//!
//! - **What it reads.** A call answers [`SUBJECTS`] subjects of `of` and names the rest after its sections. Each is
//!   read in this order: a file the index holds, for the users of all it defines; `path:start-end` or `path:line` of
//!   one, for what an edit of those lines reaches; `Name@path` or `Name@path:line`, the definitions under that path or
//!   starting on that line; else a name or `Owner.name`. `depth` follows 1 to [`DEEPEST`] levels of callers of a name,
//!   1 by default. A file, and a symbol whose users run none of its code, as a plain field, a constant, an auto
//!   property or a type no code calls, lists direct users at any depth, and says so past 1. `language` keeps the
//!   graphs it names, a file or a span of another graph answering so.
//! - **`exact`.** `exact: true` lists only the uses the explicit set leaves unmarked: the callers walk takes
//!   `SAME_FILE` as its floor, so a deeper level follows exact calls alone, and the other uses and file-level users
//!   bound below it are dropped. A section counts what it left out, the callers and file-level users the walk's floor
//!   left out as the engine counts them. A span's line on the uses beside the calls of a definition counts those
//!   `exact` keeps, and its reach still counts every bound call. The schema declares it, and the legend of an answer
//!   that holds a mark names it too.
//! - **The queries.** A name's references query selects as the explicit `find_references` does, and each definition
//!   answered asks it once, the passed-over ones pinned by file and line. For a function, a method, a macro or a symbol
//!   with calls, a callers walk to `depth`, at most [`WALKED`] symbols, adds the callers through an interface method or
//!   a field and the deeper levels; for a type others name as a parent, its implementations, and for a method, the
//!   methods that override or implement it, at most [`IMPLEMENTORS`] of each. For a property that writes an accessor
//!   with a body, C#'s or Kotlin's, a callers walk one level deep, with no cap, as its references have none, adds, for
//!   C#, the users that reach it only through the property of a parent it stands for; at a depth past 1, a walk that
//!   stops at [`WALKED`] symbols, or at the direct users where they are more, adds the callers of the users that run
//!   such an accessor. Past that depth a walked section counts the direct users whose callers no level follows, since
//!   they do not run the symbol: a function read as a value, a type named in a signature. A name's queries of one graph
//!   share what they resolve, so that graph resolves the name once for them all.
//!   A file asks one segment analysis of all its lines, the callers and users of each definition and its direct
//!   includers, the uses outside a call of each type, function or method it defines, as a type or as a value, and the
//!   implementations of each type others name as a parent; uses inside the file are left out, and a line is listed once
//!   for each name it uses. In the [`USE_FILES_FAMILY`] graph, the users of a field, a variable or a constant whose
//!   name more than [`USE_FILES`] files use go unread, and the section names it with that count of files. The files
//!   whose top level uses one of its definitions follow the files that use them, each once with its first such line; a
//!   file whose top level names only a member of one is counted, not listed: of 30 such files sampled, at most 2 used
//!   the file (#1965). A span asks the segment analysis `impact_of_edit` asks, every call kept where that tool keeps
//!   50, and a line under a definition says which uses its reach leaves out, those in file-level code among them.
//! - **A section** opens `== <qualified name> (<family> <kind>) <file:lines>: <counts by kind> in <n> files`, its
//!   file-level users counted after them, or `file-level code of <n> files; no bound use inside a definition` where it
//!   has those alone, or `no bound use` where it has neither, then a
//!   block per file, those of test code last and marked, a line per use: its line number, that line as the file holds
//!   it now, trimmed and cut at 160 bytes, and the kind of use, the definition it sits in, the method or property a
//!   call binds through, a call in a closure ([ADR 3.261](/design-docs/adr/3.261-closure-calls.md)) and test code. Past
//!   the first level of callers, those in test code are counted on the level's line and not listed. A `~` mark names
//!   the tier that bound a use the explicit set marks `likely`, as `~import` for one bound through what the caller's
//!   file imports or includes, `?` marks one it marks `guess`, and a legend ends an answer that holds a mark, saying
//!   too that an unmarked use is bound exactly. The files whose top level uses the symbol, or calls a caller, follow
//!   their level's blocks under a line that counts them, a block each with the first line that names it, marked as
//!   the first use in file-level code, since the graph keeps no later one
//!   ([ADR 3.112](/design-docs/adr/3.112-file-scope-names.md)); past the first level, the level's line counts them
//!   too, first where the level holds no caller, and an answer that lists one there ends saying once that file-level
//!   code has no caller, so a walk ends at its file. What the symbol's language records nowhere, a type's
//!   uses as one or a kind of value's reads and writes, is said, and that it misses some uses of a field. A
//!   type's section counts the impls that give it to types its implementors leave out, blanket impls and impls for
//!   types outside the graph, and a file's the impls that give its traits to types outside the graph. A file's or a
//!   span's section says what its language counts as including a file
//!   ([ADR 4.68](/design-docs/adr/4.68-importer-counts.md)), and a file's what its language leaves out for the kinds
//!   it defines.
//! - **A changed file.** A file that changed since the index read it, or no longer reads, is marked `(changed
//!   since indexed)` after its path, or after a site's line where that line names the file, since the uses the graph
//!   recorded may sit on other lines now; an answer that shows the mark ends with a line, outside the budget, that
//!   says so and names `index_stats` with `root` and `refresh: true`. The check costs a stat of each file shown, after
//!   the read that shows its lines.
//! - **Namesakes.** Each graph's pick, then the definitions it passed over that have sites, those outside vendored code
//!   first, answer as sections, [`DEFINITIONS`] at most; the rest are named with their counts of sites, the uses of
//!   their kind that their language leaves out of those counts, all or some, and `file:line` to pin. One that no pin
//!   tells from an answered one of its qualified name on its line is among the rest, whatever its sites, and says so.
//! - **Ambiguous sites** ([ADR 4.12](/design-docs/adr/4.12-ambiguous-call-counts.md)) follow the bound ones in the
//!   engine's order, nearest the definition first, alike sites of one line merged, 20 lines at most, and those in
//!   vendored code counted apart for a definition that is not vendored. A callable lists the calls, then the uses of
//!   its name outside a call apart, by the same rules. The line over the calls says whether several definitions may be
//!   meant or no include of the calls' files reaches the method. A line after the calls counts those its count of
//!   arguments turned away, which cannot call it; a file's section counts them by each definition's name, and a
//!   span's for each definition it overlaps.
//! - **A miss** answers what the engine reads the name as instead, else the nearest names a search finds. The answer
//!   then ends, outside the budget, with the line `read_definitions` ends a miss with for each graph whose language
//!   leaves kinds of definition out and of whose files one spells the name
//!   ([ADR 4.104](/design-docs/adr/4.104-unrecorded-definitions.md)).
//! - **A span past the budget.** It shows the definitions whose change reaches widest, the first in the file among
//!   equal ones, in the order of the lines: as many as fit an equal part of the room with their counts, the first line
//!   that uses each and the names of the other files. A line counts the others and names what answers them: a shorter
//!   range, one by its name, or the file.
//! - **The budget.** 20,000 bytes, the line that names the repository among them. An answer that fits is written whole;
//!   past it each section takes a share of the budget by its estimated size, 600 bytes at least, and passes what it
//!   leaves to the next. A section shows each file whose lines fit what is left, in the order of its files, and names
//!   the others with their counts; the first file alone is cut at a line, and a list that read 100 files that did not
//!   fit reads no more. The names end at 1,000 bytes, the rest counted. A section keeps its first file and its first
//!   unbound site whatever its share, and leaves the bytes those take to the lists after one that is cut. Where the
//!   sections of several subjects pass the budget at their least, they share the 1,000 bytes of names, and a call of 8
//!   names with up to 24 sections can still pass it: 36,514 bytes was the most over 1,202 such calls.

mod render;

use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;

use kartta::{
    Access, Ambiguous, Definition, FileScope, Graph, Limits, Queries, References, SegmentQuery,
    Selector, SiteQuery, SymbolKind, Walk, ask_reading, confidence, is_parent, is_referent,
    namesakes,
};
use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use super::{Arguments, echoed, from_root, loaded_upfront, push_unrecorded_definitions, schema};
use crate::languages::CATALOG;
use crate::render::{
    UnrecordedDefinitions, misses_some_uses, records_no_type_use, top_level_users, unrecorded_uses,
};
use crate::server::{Misses, Server, selected};
use crate::state::Indexed;

/// How many subjects one call answers: each answers its own sections, and the answer shares one budget.
const SUBJECTS: usize = 8;

/// How many of the definitions a name selects answer as sections of their own; the rest are named to pin.
const DEFINITIONS: usize = 3;

/// The deepest level of callers a call follows.
const DEEPEST: u32 = 3;

/// How many symbols a walk over callers reaches before it stops, the symbol it starts from included.
const WALKED: usize = 500;

/// How many implementors a type's section reads from the engine.
const IMPLEMENTORS: usize = 500;

/// How many calls away a span of lines counts the reach of a change, as `impact_of_edit` counts it.
const REACH_DEPTH: u32 = 3;

/// The most files that may use the name of a field, a variable or a constant of [`USE_FILES_FAMILY`] whose users a
/// file's section reads; past it the section names the definition with that count of files and reads none of its users.
const USE_FILES: usize = 2_000;

/// The graph whose file sections read users within [`USE_FILES`]; every other graph's read them all.
const USE_FILES_FAMILY: &str = "cpp";

/// The names a call's subjects are read by: the schema's, and those an agent guesses for them.
const OF_NAMES: [&str; 9] = [
    "of", "name", "names", "symbol", "symbols", "file", "files", "path", "target",
];

/// The names a call's depth is read by.
const DEPTH_NAMES: [&str; 3] = ["depth", "hops", "levels"];

/// The names a call's languages are read by.
const LANGUAGE_NAMES: [&str; 3] = ["language", "languages", "lang"];

/// What a call that names no subject answers.
const MISSING: &str = "find_usages needs of: a symbol name or Owner.name, Name@path or Name@path:line, a file path, or \
                       path:10-40";

#[tool_router(router = find_usages_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "find_usages",
        description = "Find every place that calls, reads, writes, implements or imports a symbol or a file, with \
                       its line where recorded, in place of a text search; several in one call.",
        input_schema = schema(
            vec![
                (
                    "of",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "A name or Owner.name, alone or as Name@path[:line]; a file path, users \
                                        of all it defines; path:10-40, what its edit reaches, but not \
                                        file-level users of callers."
                    })
                ),
                (
                    "depth",
                    json!({"type": "integer", "description": "Caller levels, 1 (default) to 3."})
                ),
                (
                    "language",
                    json!({
                        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                        "description": "Only this language, as go, cpp or typescript."
                    })
                ),
                (
                    "exact",
                    json!({"type": "boolean", "description": "Only uses bound exactly."})
                ),
            ]
        ),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_find_usages(&self, arguments: JsonObject) -> Result<String, String> {
        let arguments = Arguments(arguments);
        let root = match self.repository(&arguments) {
            Ok(root) => root,
            Err(line) => return Ok(line),
        };
        let mut subjects = arguments.strings(&OF_NAMES);
        subjects.retain(|subject| !subject.trim().is_empty());
        if subjects.is_empty() {
            return Ok(MISSING.to_owned());
        }
        let mut languages: Vec<String> = (arguments.strings(&LANGUAGE_NAMES).iter())
            .map(|language| echoed(&language.trim().to_lowercase()).into_owned())
            .filter(|language| !language.is_empty())
            .collect();
        languages.dedup();
        let languages = (!languages.is_empty()).then_some(languages);
        if let Err(line) = CATALOG.check(languages.as_deref()) {
            return Ok(line);
        }
        let depth = depth(&arguments);
        let exact = arguments
            .0
            .get("exact")
            .and_then(serde_json::Value::as_bool);
        let floor = if exact == Some(true) {
            confidence::SAME_FILE
        } else {
            0
        };
        let left_out = subjects.split_off(subjects.len().min(SUBJECTS));
        let asked: Vec<Asked> = (subjects.into_iter())
            .map(|written| Asked::of(&root, written))
            .collect();
        self.compact_answer(root, move |indexed| {
            let ask = Ask {
                indexed,
                languages: languages.as_deref(),
                depth,
                floor,
                misses: Misses::of(indexed),
            };
            let found: Vec<Subject<'_>> = asked.iter().map(|asked| ask.subject(asked)).collect();
            let mut answer = render::answer(indexed.engine.index(), &found, &left_out);
            let sections = found.iter().flat_map(|subject| &subject.sections);
            push_unrecorded_definitions(
                &mut answer,
                sections.flat_map(|section| match section {
                    Section::Missed(_, unrecorded) => &unrecorded[..],
                    _ => &[],
                }),
            );
            answer
        })
        .await
    }
}

/// The caller levels a call asks for: its depth read as a whole number, within 1 to [`DEEPEST`], and 1 where it names
/// none or a value of another kind.
fn depth(arguments: &Arguments) -> u32 {
    let asked = DEPTH_NAMES
        .iter()
        .find_map(|name| arguments.0.get(*name)?.as_u64());
    asked.map_or(1, |depth| {
        u32::try_from(depth).unwrap_or(DEEPEST).clamp(1, DEEPEST)
    })
}

/// One subject as a call wrote it, and its parts read from the repository root.
#[derive(Debug)]
struct Asked {
    written: String,
    /// The whole subject read as a path from the root, a `:line` or `:start-end` after it kept.
    whole: String,
    /// The path before a `:line` or `:start-end` the subject ends with, and those lines.
    spanned: Option<(String, u32, u32)>,
    /// The name before an `@`, and the path and line after it.
    pinned: Option<(String, String, Option<u32>)>,
}

impl Asked {
    /// The subject `written` of a call about `root`.
    fn of(root: &Path, written: String) -> Self {
        let text = written.trim();
        let whole = from_root(root, text);
        let spanned =
            lines_after(text).map(|(path, start, end)| (from_root(root, path), start, end));
        let pinned = text.split_once('@').map(|(name, place)| {
            let (path, line) =
                lines_after(place).map_or((place, None), |(path, start, _)| (path, Some(start)));
            (name.trim().to_owned(), from_root(root, path.trim()), line)
        });
        Self {
            written,
            whole,
            spanned,
            pinned,
        }
    }
}

/// The text before a `:line` or `:start-end` that `text` ends with, and the first and last of those lines; `None`
/// when it ends with none, or with lines that run backwards or start at 0.
fn lines_after(text: &str) -> Option<(&str, u32, u32)> {
    let (before, lines) = text.rsplit_once(':')?;
    let (start, end) = lines.split_once('-').unwrap_or((lines, lines));
    let (start, end) = (
        start.trim().parse::<u32>().ok()?,
        end.trim().parse::<u32>().ok()?,
    );
    (start > 0 && start <= end && !before.is_empty()).then_some((before, start, end))
}

/// What one call asks of an index: the languages it narrows to, how many levels of callers it follows, and the least
/// confidence a use it lists needs, `SAME_FILE` where `exact` asks for the unmarked uses alone.
struct Ask<'g, 'l> {
    indexed: &'g Indexed,
    languages: Option<&'l [String]>,
    depth: u32,
    floor: u8,
    misses: Misses<'g>,
}

/// What a subject found: the sections it answers, and the definitions its name selects past them.
#[derive(Debug)]
pub(super) struct Subject<'g> {
    pub(super) written: &'g str,
    pub(super) sections: Vec<Section<'g>>,
    pub(super) namesakes: Option<Namesakes<'g>>,
}

/// The definitions a name selects past the ones answered as sections.
#[derive(Debug)]
pub(super) struct Namesakes<'g> {
    pub(super) name: &'g str,
    /// How many definitions the name selects, the answered ones included.
    pub(super) total: usize,
    /// The ones not answered, each with its count of sites, the most first, and the uses of its kind its graph records
    /// nowhere, which that count holds none of.
    pub(super) others: Vec<(Definition<'g>, usize, Option<&'static str>)>,
}

/// One section of an answer.
#[derive(Debug)]
pub(super) enum Section<'g> {
    /// The usages of one symbol.
    Symbol(Box<Usages<'g>>),
    /// The users of a file's definitions.
    File(Box<FileUsers<'g>>),
    /// What an edit of a span of lines reaches.
    Span(SpanReach<'g>),
    /// Why the subject answers no usages: a path the index does not hold, a file no graph holds.
    Said(String),
    /// What a name that selects no symbol names instead, and which graphs hold no definition of its kind.
    Missed(String, Vec<UnrecordedDefinitions<'g>>),
}

/// The usages of one symbol.
#[derive(Debug)]
pub(super) struct Usages<'g> {
    pub(super) family: &'g str,
    pub(super) symbol: Definition<'g>,
    /// Every bound site, implementor and override, each with the level it sits at: 1 for a site of the symbol itself.
    pub(super) rows: Vec<Row<'g>>,
    /// The files whose top level calls or uses the symbol, or a caller of it, each with its first such line.
    pub(super) top_level: Vec<FileScope<'g>>,
    /// The calls of its name that bound no definition, and for a symbol no walk over callers starts from, the uses too.
    pub(super) ambiguous: Vec<Ambiguous<'g>>,
    /// How many of [`Self::ambiguous`] the engine counts, those it lists included.
    pub(super) ambiguous_total: usize,
    /// Of the calls [`Self::ambiguous_total`] counts, those whose file has no include that reaches the symbol.
    pub(super) not_included: usize,
    /// The calls of its name that bound no definition and pass a count of arguments it does not take.
    pub(super) ambiguous_other_arity: usize,
    /// For a callable, the uses of its name outside a call that bound no definition, in the engine's order.
    pub(super) ambiguous_uses: Vec<Ambiguous<'g>>,
    pub(super) implementors_left_out: ImplementorsLeftOut,
    /// The overrides of a method the engine counts past those it lists.
    pub(super) overrides_unlisted: usize,
    /// The caller levels the call asked for, and what the walk over them left out.
    pub(super) depth: u32,
    /// How many of its direct users the levels past the first do not follow, since no use of theirs runs it. `None`
    /// where no use of the symbol runs it, as for a plain field, a constant or a type no code calls.
    pub(super) unfollowed: Option<usize>,
    pub(super) unexpanded: usize,
    /// Where the walk's cap stopped it: that cap, the last level it holds whole, and how many callers it turned away.
    pub(super) turned_away: Option<(usize, u32, usize)>,
    pub(super) local_value: bool,
    /// What its graph records of the uses of the symbol's kind where it leaves some out, and what grep finds.
    pub(super) unrecorded: Option<&'static str>,
    /// The uses `exact` left out, as the engine counts the callers its floor leaves out.
    pub(super) loose: usize,
}

/// What the rows of a type's implementors leave out: the implementors the engine counts past them, the blanket impls
/// that give the type to types they name none of, the impls that give it to types outside the graph, and the
/// registrations with it whose class binds to no one type of the graph.
#[derive(Debug, Default)]
pub(super) struct ImplementorsLeftOut {
    pub(super) past: usize,
    pub(super) blanket_impls: usize,
    pub(super) outside_type_impls: usize,
    pub(super) registrations: usize,
}

/// One place that uses a subject.
#[derive(Debug, Clone, Copy)]
pub(super) struct Row<'g> {
    pub(super) file: &'g str,
    pub(super) line: u32,
    /// How many calls away from the subject: 1 uses it directly.
    pub(super) depth: u32,
    pub(super) used: Used<'g>,
    /// The definition the site sits in, or for an implementor the implementor itself.
    pub(super) holder: Definition<'g>,
    /// The definition of a file the site uses, for a file's users; `None` for a symbol's own section.
    pub(super) target: Option<&'g str>,
    pub(super) confidence: u8,
    pub(super) in_closure: bool,
}

/// How a row uses its subject.
#[derive(Debug, Clone, Copy)]
pub(super) enum Used<'g> {
    /// Calls it, or reaches it through the method, the property or the field it names.
    Call(Option<Definition<'g>>),
    /// Calls a method on a value of the named type, which the graph does not hold and the subject's type is below.
    CallOnOutside(&'g str),
    /// Touches it outside a call.
    Access(Access),
    /// Calls or touches it; the engine does not say which.
    Use,
    /// Names it as a parent, so many parents away, implements it by its method set alone, or is registered with it.
    Implements {
        depth: u32,
        by_methods: bool,
        registered: bool,
    },
    /// Overrides it, or implements it where its own type is an interface or a trait, declared by a type so many parents
    /// below its own.
    Overrides { depth: u32, implements: bool },
}

/// The users of every definition a file holds, outside the file.
#[derive(Debug)]
pub(super) struct FileUsers<'g> {
    pub(super) file: &'g str,
    pub(super) family: &'g str,
    pub(super) definitions: usize,
    pub(super) rows: Vec<Row<'g>>,
    /// The files that include or import it directly.
    pub(super) included_by: Vec<&'g str>,
    /// The calls of each definition's name that bound no definition, by name.
    pub(super) ambiguous: Vec<(&'g str, usize)>,
    /// Of those calls, the ones whose file has no include that reaches the definition.
    pub(super) not_included: usize,
    /// The calls of each definition's name that bound no definition and pass a count of arguments it does not take, by
    /// name.
    pub(super) ambiguous_other_arity: Vec<(&'g str, usize)>,
    /// What the file's language counts as including a file ([ADR 4.68](/design-docs/adr/4.68-importer-counts.md)).
    pub(super) includers: Option<&'static str>,
    /// What its language records of the uses of its definitions' kinds where it leaves some out, each once.
    pub(super) unrecorded: Vec<&'static str>,
    /// The implementors of its parent types the engine counts past those it lists.
    pub(super) implementors_unlisted: usize,
    /// The impls that give its traits to types outside the graph.
    pub(super) outside_type_impls: usize,
    /// The uses `exact` left out.
    pub(super) loose: usize,
    /// The other files whose top level calls or uses one of its definitions that no type owns, each once with its
    /// first such line, in path order.
    pub(super) top_level: Vec<FileScope<'g>>,
    /// The other files whose top level names only a member of one of its types or namespaces, which go unlisted.
    pub(super) top_level_members: usize,
    /// The definitions whose users went unread because more than [`USE_FILES`] files use their names, each by its
    /// qualified name with that count of files, the most first.
    pub(super) unresolved: Vec<(&'g str, usize)>,
    /// The levels of callers the call asked for, which a file does not follow: it lists direct users alone.
    pub(super) depth: u32,
}

/// What an edit of a span of one file's lines reaches.
#[derive(Debug)]
pub(super) struct SpanReach<'g> {
    pub(super) file: &'g str,
    pub(super) family: &'g str,
    pub(super) lines: (u32, u32),
    pub(super) symbols: Vec<Reached<'g>>,
    pub(super) included_by: Vec<&'g str>,
    /// What the file's language counts as including a file ([ADR 4.68](/design-docs/adr/4.68-importer-counts.md)).
    pub(super) includers: Option<&'static str>,
    /// What the file's language leaves out of the uses of a type, where the span overlaps one.
    pub(super) unrecorded: Option<&'static str>,
    /// The direct callers and users, the uses beside the calls, and the files whose top level uses a definition that
    /// `exact` left out.
    pub(super) loose: usize,
}

/// One definition a span overlaps, with its direct callers or users and the reach of a change to it.
#[derive(Debug)]
pub(super) struct Reached<'g> {
    pub(super) definition: Definition<'g>,
    pub(super) rows: Vec<Row<'g>>,
    /// Whether the rows are a value's users rather than callers.
    pub(super) users: bool,
    pub(super) reach: usize,
    pub(super) by_depth: Vec<usize>,
    pub(super) affected_files: usize,
    pub(super) truncated: bool,
    pub(super) ambiguous: usize,
    pub(super) not_included: usize,
    pub(super) ambiguous_other_arity: usize,
    pub(super) value_reads: usize,
    pub(super) type_uses: usize,
    pub(super) file_scope: Vec<FileScope<'g>>,
}

/// The selector that picks `definition` alone: its qualified name, its file and its line.
const fn pinned<'g>(definition: &Definition<'g>) -> Selector<'g> {
    Selector::new(definition.qualified_name, Some(definition.file))
        .with_line(Some(definition.line))
        .with_candidate_limit(0)
}

/// Whether a symbol of `kind` is called, so a walk over its callers reaches what its sites do not list.
const fn is_callable(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Function | SymbolKind::Method | SymbolKind::Macro
    )
}

impl<'g> Ask<'g, '_> {
    /// What `asked` finds: a file's users, a span's reach, or a symbol's usages, in that order of reading.
    fn subject(&self, asked: &'g Asked) -> Subject<'g> {
        let index = self.indexed.engine.index();
        let said = |line: String| Subject {
            written: &asked.written,
            sections: vec![Section::Said(line)],
            namesakes: None,
        };
        let held = |path: &str| index.entry(path).map(|entry| entry.kind());
        match held(&asked.whole) {
            Some(kartta::EntryKind::Dir) => {
                return said(format!(
                    "{:?} is a directory - name one of its files, which glob lists",
                    asked.whole
                ));
            }
            Some(_) => return self.file(asked, &asked.whole),
            None => {}
        }
        if let Some((path, start, end)) = &asked.spanned
            && held(path).is_some_and(|kind| kind != kartta::EntryKind::Dir)
        {
            return self.span(asked, path, (*start, *end));
        }
        let Some((name, path, line)) = &asked.pinned else {
            let name = asked.written.trim().trim_end_matches("()");
            return self.symbol(asked, Selector::new(name, None));
        };
        match crate::paths::held_prefix(index, path, crate::config::ToolSet::Compact) {
            Ok(prefix) => {
                let name = name.trim_end_matches("()");
                self.symbol(asked, Selector::new(name, Some(prefix)).with_line(*line))
            }
            Err(why) => said(why),
        }
    }

    /// The sections of the definitions `written` selects: up to [`DEFINITIONS`] of them, those outside vendored code
    /// first, the rest named; or the line that names what it selects instead.
    fn symbol(&self, asked: &'g Asked, written: Selector<'g>) -> Subject<'g> {
        let searched = selected(self.indexed, self.languages);
        let written = written.with_candidate_limit(usize::MAX);
        let (found, [read_as]) = ask_reading(
            searched.iter().copied(),
            [written],
            is_referent,
            |(family, graph), [named]| {
                let mut queries = graph.queries();
                let references = queries.references(named, SiteQuery::new(usize::MAX))?;
                Some((family, graph, queries, references))
            },
        );
        if found.is_empty() {
            let named = written.with_name(read_as.as_deref().unwrap_or(written.name));
            return Subject {
                written: &asked.written,
                sections: vec![Section::Missed(
                    render::missed(&searched, named),
                    (self.misses).unrecorded_definitions(&searched, named),
                )],
                namesakes: None,
            };
        }
        self.chosen(asked, written.name, found)
    }

    /// The sections of the definitions each family's `found` selects, in the order [`namesakes`] reads them, the
    /// passed-over ones that have no sites left out, at most [`DEFINITIONS`] of them.
    fn chosen(
        &self,
        asked: &'g Asked,
        name: &'g str,
        found: Vec<(&'g str, &'g Graph, Queries<'g>, References<'g>)>,
    ) -> Subject<'g> {
        let total = (found.iter())
            .map(|(_, _, _, references)| 1 + references.passed_over)
            .sum();
        let order = namesakes(found.iter().map(|(_, _, _, references)| references));
        let mut found: Vec<_> = (found.into_iter())
            .map(|(family, graph, queries, references)| (family, graph, queries, Some(references)))
            .collect();
        let mut sections = Vec::new();
        let mut others = Vec::new();
        for namesake in order {
            let (family, graph, queries, references) = &mut found[namesake.part];
            let pick = Pick {
                family,
                graph,
                queries,
                symbol: namesake.symbol,
                sites: namesake.sites,
                references: if namesake.picked {
                    references.take()
                } else {
                    None
                },
            };
            match self.answered(pick, sections.len()) {
                Ok(usages) => sections.push(Section::Symbol(Box::new(usages))),
                Err(other) => others.push(other),
            }
        }
        let namesakes = (total > sections.len()).then_some(Namesakes {
            name,
            total,
            others,
        });
        Subject {
            written: &asked.written,
            sections,
            namesakes,
        }
    }

    /// The usages of `pick` while fewer than [`DEFINITIONS`] sections are `answered` and it is a family's own pick, or
    /// has sites and is the one its pin selects; else the pick with its count of sites and the uses of its kind that
    /// count holds none of, to name.
    fn answered(
        &self,
        pick: Pick<'_, 'g>,
        answered: usize,
    ) -> Result<Usages<'g>, (Definition<'g>, usize, Option<&'static str>)> {
        let gap = unrecorded_uses((pick.family, pick.graph.conventions()), pick.symbol.kind);
        let named = (pick.symbol, pick.sites, gap);
        if answered >= DEFINITIONS || (pick.references.is_none() && pick.sites == 0) {
            return Err(named);
        }
        let references = (pick.references).or_else(|| {
            (pick.queries)
                .references(pinned(&pick.symbol), SiteQuery::new(usize::MAX))
                .filter(|selected| selected.symbol == pick.symbol)
        });
        references
            .map(|references| self.usages((pick.family, pick.graph), pick.queries, &references))
            .ok_or(named)
    }

    /// The usages of the symbol `references` selected in `graph`: its sites, and for a callable the callers a walk
    /// reaches to the call's depth, for a type its implementors, and for a method its overrides.
    fn usages(
        &self,
        (family, graph): (&'g str, &'g Graph),
        queries: &mut Queries<'g>,
        references: &References<'g>,
    ) -> Usages<'g> {
        let symbol = references.symbol;
        let walk = (is_callable(symbol.kind) || references.counts.calls > 0)
            .then(|| {
                queries.callers(
                    pinned(&symbol),
                    Limits::new(self.depth)
                        .with_max_symbols(WALKED)
                        .with_min_confidence(self.floor),
                )
            })
            .flatten();
        let mut rows: Vec<Row<'g>> = Vec::new();
        let mut top_level = references.file_scope.clone();
        if let Some(walk) = &walk {
            rows.extend(walk.reached.iter().map(caller));
            rows.extend(walk.self_call.iter().map(|own| Row {
                file: symbol.file,
                line: own.line,
                depth: 1,
                used: Used::Call(None),
                holder: symbol,
                target: None,
                confidence: own.confidence,
                in_closure: false,
            }));
            top_level.extend(walk.file_scope.iter().filter(|scope| scope.depth > 1));
        }
        let sites = (references.sites.iter()).filter(|site| walk.is_none() || !site.call);
        rows.extend(sites.map(|site| Row {
            file: site.site_of.file,
            line: site.line,
            depth: 1,
            used: if site.call {
                Used::Call(None)
            } else {
                Used::Access(site.access)
            },
            holder: site.site_of,
            target: None,
            confidence: site.confidence,
            in_closure: site.in_closure,
        }));
        let property = (walk.is_none())
            .then(|| self.property(graph, queries, &symbol))
            .flatten();
        if let Some(property) = &property {
            let unlisted = |user: &&kartta::Reached<'g>| user.depth > 1 || user.through.is_some();
            rows.extend(property.reached.iter().filter(unlisted).map(caller));
            top_level.extend(&property.file_scope);
        }
        let run = walk.as_ref().or(property.as_ref());
        let walked = (run.map(|walk| Walked::of(walk, self.depth))).unwrap_or_default();
        let (implementors, implementors_left_out) = implementors(graph, &symbol);
        rows.extend(implementors);
        let (overrides, overrides_unlisted) = overrides(graph, &symbol);
        rows.extend(overrides);
        let loose = left_out_below(self.floor, walk.as_ref(), &mut rows, &mut top_level)
            + property.as_ref().map_or(0, |walk| walk.below_confidence);
        let (ambiguous, ambiguous_uses): (Vec<Ambiguous<'g>>, Vec<Ambiguous<'g>>) =
            (references.ambiguous_sites.iter()).partition(|site| walk.is_none() || site.call);
        Usages {
            family,
            symbol,
            rows,
            top_level,
            ambiguous_total: references.ambiguous - ambiguous_uses.len(),
            not_included: references.not_included,
            ambiguous_other_arity: references.ambiguous_other_arity,
            ambiguous,
            ambiguous_uses,
            implementors_left_out,
            overrides_unlisted,
            depth: self.depth,
            unfollowed: run.map(|walk| self.unfollowed(walk, references)),
            unexpanded: walked.unexpanded,
            turned_away: walked.turned_away,
            local_value: references.local_value,
            unrecorded: unrecorded((family, graph), symbol.kind),
            loose,
        }
    }

    /// The walk over the uses of `symbol` where it is a property whose signature writes an accessor with a body, as
    /// C#'s and Kotlin's do: its direct users that run such an accessor, with no cap and at any confidence, those that
    /// reach it only through the property of a parent it stands for among them, and past the first level their callers,
    /// while fewer symbols than their [`cap`] are reached.
    fn property(
        &self,
        graph: &'g Graph,
        queries: &mut Queries<'g>,
        symbol: &Definition<'g>,
    ) -> Option<Walk<'g>> {
        let may_run = match symbol.kind {
            SymbolKind::Field => true,
            SymbolKind::Variable | SymbolKind::Constant => self.depth > 1,
            _ => false,
        };
        let direct = (may_run && graph.conventions().accessor_words.is_some())
            .then(|| queries.callers(pinned(symbol), Limits::new(1)))
            .flatten()
            .filter(|walk| walk.accessor)?;
        if self.depth == 1 {
            return Some(direct);
        }
        let limits = Limits::new(self.depth)
            .with_max_symbols(cap(direct.reached.len()))
            .with_min_confidence(self.floor);
        let mut walk = queries.callers(pinned(symbol), limits)?;
        walk.below_confidence -= (direct.reached.iter().map(|user| user.confidence))
            .chain(direct.self_call.iter().map(|own| own.confidence))
            .filter(|&confidence| confidence < self.floor)
            .count();
        walk.reached.retain(|caller| caller.depth > 1);
        walk.reached.extend(direct.reached);
        Some(walk)
    }

    /// How many direct users of `references`' symbol have their callers at no level: those `walk` does not reach above
    /// the last level asked. Their uses do not run the symbol, as a read of a function as a value, a type named in a
    /// signature, or a read of a property whose setter alone has a body; one that also calls a caller is reached a
    /// level or more later, and the last level's callers are not followed. None at a depth of 1, nor where the cap
    /// stopped `walk` among the direct users, so that it follows none of them.
    fn unfollowed(&self, walk: &Walk<'g>, references: &References<'g>) -> usize {
        if self.depth == 1 || walk.whole_depth == 0 {
            return 0;
        }
        let mut users: HashSet<Definition<'_>> = (references.sites.iter())
            .filter(|site| site.confidence >= self.floor)
            .map(|site| site.site_of)
            .collect();
        users.remove(&references.symbol);
        let followed = (walk.reached.iter())
            .filter(|reached| reached.depth < self.depth)
            .filter(|reached| reached.confidence >= self.floor);
        for reached in followed {
            users.remove(&reached.symbol);
        }
        users.len()
    }

    /// The users of every definition `file` holds, from the other files: one analysis of the whole file, and the uses
    /// outside a call of each type and each function.
    fn file(&self, asked: &'g Asked, file: &'g str) -> Subject<'g> {
        let engine = &self.indexed.engine;
        let section = match engine.graph_of(file) {
            None => Section::Said(render::graphless(engine, file)),
            Some((family, _)) if !CATALOG.selects(self.languages, family) => {
                Section::Said(left_out_by_language(file, family))
            }
            Some((family, graph)) => {
                let use_files = if family == USE_FILES_FAMILY {
                    USE_FILES
                } else {
                    usize::MAX
                };
                let query = SegmentQuery::new(Limits::new(1))
                    .with_call_limit(usize::MAX)
                    .with_use_file_limit(use_files);
                graph
                    .analyze_segment(file, 1..=u32::MAX, query)
                    .map_or_else(
                        || Section::Said(render::graphless(engine, file)),
                        |segment| {
                            let mut users = file_users(graph, family, file, segment);
                            users.loose = below(&mut users.rows, self.floor, |row| row.confidence)
                                + below(&mut users.top_level, self.floor, |scope| scope.confidence);
                            users.depth = self.depth;
                            Section::File(Box::new(users))
                        },
                    )
            }
        };
        Subject {
            written: &asked.written,
            sections: vec![section],
            namesakes: None,
        }
    }

    /// What an edit of `lines` of `file` reaches: each definition they overlap, with its direct callers or users and
    /// the callers a change to it reaches within [`REACH_DEPTH`] calls.
    fn span(&self, asked: &'g Asked, file: &'g str, lines: (u32, u32)) -> Subject<'g> {
        let engine = &self.indexed.engine;
        let limits = Limits::new(REACH_DEPTH).with_max_symbols(WALKED);
        let query = SegmentQuery::new(limits).with_call_limit(usize::MAX);
        let selected = engine.graph_of(file).map(|(family, graph)| {
            let segment = CATALOG
                .selects(self.languages, family)
                .then(|| graph.analyze_segment(file, lines.0..=lines.1, query));
            (family, graph, segment)
        });
        let section = match selected {
            None | Some((_, _, Some(None))) => Section::Said(render::graphless(engine, file)),
            Some((family, _, None)) => Section::Said(left_out_by_language(file, family)),
            Some((family, graph, Some(Some(mut segment)))) => {
                let unrecorded = (segment.symbols.iter())
                    .map(|symbol| symbol.definition.kind)
                    .find(|kind| kind.is_type())
                    .and_then(|kind| unrecorded((family, graph), kind));
                let mut loose = if self.floor > 0 {
                    segment.symbols.iter_mut().map(drop_loose_uses).sum()
                } else {
                    0
                };
                let mut symbols: Vec<Reached<'_>> =
                    segment.symbols.into_iter().map(reached).collect();
                loose += (symbols.iter_mut())
                    .map(|symbol| {
                        below(&mut symbol.rows, self.floor, |row| row.confidence)
                            + below(&mut symbol.file_scope, self.floor, |scope| scope.confidence)
                    })
                    .sum::<usize>();
                Section::Span(SpanReach {
                    file,
                    family,
                    lines,
                    symbols,
                    included_by: segment.included_by,
                    includers: graph.conventions().includers,
                    unrecorded,
                    loose,
                })
            }
        };
        Subject {
            written: &asked.written,
            sections: vec![section],
            namesakes: None,
        }
    }
}

/// The line that answers a file of the graph of `family` that the call's `language` leaves out.
fn left_out_by_language(file: &str, family: &str) -> String {
    format!(
        "{file} is in the {family} graph, which language leaves out - drop language, or name {family}"
    )
}

/// What `graph` records of the uses of a symbol of `kind` where it leaves some out, and what grep finds: a type's uses
/// as one where its language records none, the reads and writes of a kind of value it records none of, and the uses of
/// a kind it misses some of.
fn unrecorded((family, graph): (&str, &Graph), kind: SymbolKind) -> Option<&'static str> {
    let conventions = graph.conventions();
    if records_no_type_use(conventions, kind) {
        return Some(
            "no use of a type where code names it as one, as a declaration, a signature or an import, so grep finds \
             those",
        );
    }
    if misses_some_uses(family, kind) {
        return Some("only some uses of a field, so grep finds the rest");
    }
    conventions
        .unrecorded_data
        .contains(&kind)
        .then_some("no read or write of a value of its kind, so grep finds those")
}

/// A definition a name selects, and what selected it.
struct Pick<'p, 'g> {
    family: &'g str,
    graph: &'g Graph,
    /// The queries of its graph, which share what they resolve.
    queries: &'p mut Queries<'g>,
    symbol: Definition<'g>,
    sites: usize,
    /// The references query that selected it as its family's pick; `None` for one it passed over.
    references: Option<References<'g>>,
}

/// How many symbols a walk that lists `direct` users stops at: [`WALKED`], or the symbol it starts from and those users
/// where they are more.
fn cap(direct: usize) -> usize {
    WALKED.max(direct + 1)
}

/// What a walk over callers left out past the levels it lists.
#[derive(Debug, Default)]
struct Walked {
    unexpanded: usize,
    turned_away: Option<(usize, u32, usize)>,
}

impl Walked {
    /// What `walk`, asked for `depth` levels, left out: the callers at its last level when it lists more than one, and
    /// what its cap turned away.
    fn of(walk: &Walk<'_>, depth: u32) -> Self {
        Self {
            unexpanded: if depth > 1 && !walk.truncated {
                walk.unexpanded
            } else {
                0
            },
            turned_away: walk.truncated.then(|| {
                let direct = walk.reached.iter().filter(|user| user.depth == 1);
                (cap(direct.count()), walk.whole_depth, walk.turned_away)
            }),
        }
    }
}

/// The rows of the implementors of `symbol` when it is a type others name as a parent, with what they leave out.
fn implementors<'g>(
    graph: &'g Graph,
    symbol: &Definition<'g>,
) -> (Vec<Row<'g>>, ImplementorsLeftOut) {
    if !is_parent(symbol.kind) {
        return (Vec::new(), ImplementorsLeftOut::default());
    }
    let Some(found) = graph.implementations(pinned(symbol), u32::MAX, IMPLEMENTORS) else {
        return (Vec::new(), ImplementorsLeftOut::default());
    };
    let rows = (found.found.iter())
        .map(|implementor| Row {
            file: implementor.symbol.file,
            line: implementor.symbol.line,
            depth: 1,
            used: Used::Implements {
                depth: implementor.depth,
                by_methods: implementor.by_method_set,
                registered: implementor.by_registration,
            },
            holder: implementor.symbol,
            target: None,
            confidence: 95,
            in_closure: false,
        })
        .collect();
    let left_out = ImplementorsLeftOut {
        past: found.total - found.found.len(),
        blanket_impls: found.blanket_impls.len(),
        outside_type_impls: found.outside_type_impls.len(),
        registrations: found.outside_registrations.len(),
    };
    (rows, left_out)
}

/// The rows of the methods that override or implement `symbol` when it is a method, with how many the engine counts
/// past them.
fn overrides<'g>(graph: &'g Graph, symbol: &Definition<'g>) -> (Vec<Row<'g>>, usize) {
    if symbol.kind != SymbolKind::Method {
        return (Vec::new(), 0);
    }
    let Some(found) = graph.overrides(pinned(symbol), u32::MAX, IMPLEMENTORS) else {
        return (Vec::new(), 0);
    };
    let implements = (found.owner)
        .is_some_and(|owner| matches!(owner.kind, SymbolKind::Interface | SymbolKind::Trait));
    let rows = (found.found.iter())
        .map(|method| Row {
            file: method.symbol.file,
            line: method.symbol.line,
            depth: 1,
            used: Used::Overrides {
                depth: method.depth,
                implements,
            },
            holder: method.symbol,
            target: None,
            confidence: 95,
            in_closure: false,
        })
        .collect();
    (rows, found.total - found.found.len())
}

/// The users of the definitions `segment` holds, outside `file`: their callers, a value's users, a type's uses as a
/// type or a value, a function's reads as a value and a parent type's implementors. A line is listed once for each name
/// it uses, as its [`surest_first`] relation.
fn file_users<'g>(
    graph: &'g Graph,
    family: &'g str,
    file: &'g str,
    segment: kartta::Segment<'g>,
) -> FileUsers<'g> {
    let mut rows: Vec<Row<'g>> = Vec::new();
    let mut ambiguous = Vec::new();
    let mut not_included = 0;
    let mut ambiguous_other_arity = Vec::new();
    let mut implementors_unlisted = 0;
    let mut outside_type_impls = 0;
    let mut top_level: Vec<FileScope<'g>> = Vec::new();
    let mut member_scope: Vec<&'g str> = Vec::new();
    let mut unresolved = Vec::new();
    for symbol in &segment.symbols {
        let definition = &symbol.definition;
        if symbol.users_unresolved > 0 {
            unresolved.push((definition.qualified_name, symbol.users_unresolved));
        }
        let scopes = symbol.file_scope.iter().filter(|scope| scope.file != file);
        if definition.owner.is_some() {
            member_scope.extend(scopes.map(|scope| scope.file));
        } else {
            top_level.extend(scopes);
        }
        rows.extend(direct(symbol, Some(definition.name)).filter(|row| row.file != file));
        if symbol.ambiguous > 0 {
            ambiguous.push((definition.name, symbol.ambiguous));
        }
        not_included += symbol.not_included;
        if symbol.ambiguous_other_arity > 0 {
            ambiguous_other_arity.push((definition.name, symbol.ambiguous_other_arity));
        }
        if symbol.type_uses > 0 || symbol.value_reads > 0 {
            rows.extend(uses(graph, definition).filter(|row| row.file != file));
        }
        let (implementors, left_out) = implementors(graph, definition);
        implementors_unlisted += left_out.past;
        outside_type_impls += left_out.outside_type_impls;
        let target = Some(definition.name);
        rows.extend(
            (implementors.into_iter())
                .filter(|row| row.file != file)
                .map(|row| Row { target, ..row }),
        );
    }
    rows.sort_by_key(|row| (row.file, row.line, row.target, surest_first(row)));
    rows.dedup_by_key(|row| (row.file, row.line, row.target));
    top_level.sort_by_key(|scope| (scope.file, scope.line));
    top_level.dedup_by_key(|scope| scope.file);
    member_scope.sort_unstable();
    member_scope.dedup();
    let top_level_members = (member_scope.iter())
        .filter(|member| {
            top_level
                .binary_search_by(|scope| scope.file.cmp(member))
                .is_err()
        })
        .count();
    unresolved.sort_unstable_by_key(|&(name, files)| (Reverse(files), name));
    FileUsers {
        file,
        family,
        definitions: segment.symbols.len(),
        rows,
        included_by: segment.included_by,
        ambiguous,
        not_included,
        ambiguous_other_arity,
        includers: graph.conventions().includers,
        unrecorded: unrecorded_kinds((family, graph), &segment.symbols),
        implementors_unlisted,
        outside_type_impls,
        loose: 0,
        top_level,
        top_level_members,
        unresolved,
        depth: 1,
    }
}

/// The order of the relations one line has to one name: the highest confidence first, and at equal ones a use as a type
/// after a call or an implementor, and a read last.
const fn surest_first(row: &Row<'_>) -> (Reverse<u8>, u8) {
    let rank = match row.used {
        Used::Access(Access::Type) => 1,
        Used::Access(_) => 2,
        _ => 0,
    };
    (Reverse(row.confidence), rank)
}

/// What the language of `graph` leaves out of the uses of the kinds `symbols` define, each once.
fn unrecorded_kinds(
    (family, graph): (&str, &Graph),
    symbols: &[kartta::SegmentSymbol<'_>],
) -> Vec<&'static str> {
    let mut unrecorded: Vec<&'static str> = (symbols.iter())
        .filter_map(|symbol| unrecorded((family, graph), symbol.definition.kind))
        .collect();
    unrecorded.sort_unstable();
    unrecorded.dedup();
    unrecorded
}

/// Drops the `uses` bound below `floor`, as `confidence` reads each, and counts them.
fn below<T>(uses: &mut Vec<T>, floor: u8, confidence: impl Fn(&T) -> u8) -> usize {
    let before = uses.len();
    uses.retain(|one| confidence(one) >= floor);
    before - uses.len()
}

/// Drops the rows and the first level's file-level users bound below `floor`, and counts them with what `walk`, asked
/// with that floor, left out. The walk counts a file-level user it drops itself; one it keeps, which the references
/// query drops at the lower confidence it gives a member's file-level use, is counted here.
fn left_out_below<'g>(
    floor: u8,
    walk: Option<&Walk<'g>>,
    rows: &mut Vec<Row<'g>>,
    top_level: &mut Vec<FileScope<'g>>,
) -> usize {
    if floor == 0 {
        return 0;
    }
    let walked: HashSet<&str> = (walk.iter())
        .flat_map(|walk| &walk.file_scope)
        .filter(|scope| scope.depth == 1)
        .map(|scope| scope.file)
        .collect();
    let mut left_out =
        walk.map_or(0, |walk| walk.below_confidence) + below(rows, floor, |row| row.confidence);
    top_level.retain(|scope| {
        let kept = scope.confidence >= floor;
        left_out += usize::from(!kept && (walk.is_none() || walked.contains(scope.file)));
        kept
    });
    left_out
}

/// How a caller a walk reached uses the walk's root.
const fn called<'g>(reached: &kartta::Reached<'g>) -> Used<'g> {
    match reached.through_outside {
        Some(outside) => Used::CallOnOutside(outside),
        None => Used::Call(reached.through),
    }
}

/// A caller a walk reached, as a row of its call.
const fn caller<'g>(reached: &kartta::Reached<'g>) -> Row<'g> {
    Row {
        file: reached.symbol.file,
        line: reached.line,
        depth: reached.depth,
        used: called(reached),
        holder: reached.symbol,
        target: None,
        confidence: reached.confidence,
        in_closure: reached.in_closure,
    }
}

/// The uses of `definition` outside a call that read it as a value or name it as a type, as rows of a use of it: the
/// segment analysis lists its callers and a value's users alone.
fn uses<'g>(graph: &'g Graph, definition: &Definition<'g>) -> impl Iterator<Item = Row<'g>> {
    let query = SiteQuery::new(usize::MAX).with_access(Access::Read);
    let found = graph.references(pinned(definition), query);
    let target = Some(definition.name);
    found
        .into_iter()
        .flat_map(|found| found.sites)
        .map(move |site| Row {
            file: site.site_of.file,
            line: site.line,
            depth: 1,
            used: Used::Access(site.access),
            holder: site.site_of,
            target,
            confidence: site.confidence,
            in_closure: site.in_closure,
        })
}

/// The direct callers of `symbol`, or for a value its users, as rows of a use of `target`.
fn direct<'s, 'g>(
    symbol: &'s kartta::SegmentSymbol<'g>,
    target: Option<&'g str>,
) -> impl Iterator<Item = Row<'g>> + 's {
    let values = symbol.users.total > 0;
    let users = if values {
        &symbol.users
    } else {
        &symbol.callers
    };
    users.listed.iter().map(move |caller| Row {
        file: caller.symbol.file,
        line: caller.line,
        depth: 1,
        used: if values && caller.through.is_none() {
            Used::Use
        } else {
            called(caller)
        },
        holder: caller.symbol,
        target,
        confidence: caller.confidence,
        in_closure: caller.in_closure,
    })
}

/// Takes the loosely bound uses of `symbol` beside its calls out of their count, and answers how many they are.
const fn drop_loose_uses(symbol: &mut kartta::SegmentSymbol<'_>) -> usize {
    let uses = if symbol.type_uses > 0 {
        &mut symbol.type_uses
    } else {
        &mut symbol.value_reads
    };
    *uses -= symbol.loose_uses;
    symbol.loose_uses
}

/// One definition a span overlaps, as its analysis answers it: its direct callers, or a value's users.
fn reached(symbol: kartta::SegmentSymbol<'_>) -> Reached<'_> {
    let rows = direct(&symbol, None).collect();
    Reached {
        definition: symbol.definition,
        rows,
        users: symbol.users.total > 0,
        reach: symbol.blast.reach,
        by_depth: symbol.blast.by_depth,
        affected_files: symbol.blast.affected_files,
        truncated: symbol.blast.truncated,
        ambiguous: symbol.ambiguous,
        not_included: symbol.not_included,
        ambiguous_other_arity: symbol.ambiguous_other_arity,
        value_reads: symbol.value_reads,
        type_uses: symbol.type_uses,
        file_scope: top_level_users(&symbol.definition, &symbol.file_scope),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_reads_its_lines_after_the_last_colon_past_a_drive() {
        assert_eq!(lines_after("pkg/a.go:10-40"), Some(("pkg/a.go", 10, 40)));
        assert_eq!(lines_after("pkg/a.go:7"), Some(("pkg/a.go", 7, 7)));
        assert_eq!(
            lines_after(r"C:\r\pkg\a.go:10-40"),
            Some((r"C:\r\pkg\a.go", 10, 40))
        );
        assert_eq!(lines_after(r"C:\r\pkg\a.go"), None);
        assert_eq!(lines_after("pkg/a.go:0"), None);
        assert_eq!(lines_after("pkg/a.go:40-10"), None);
        assert_eq!(lines_after("Greet"), None);
    }

    #[test]
    fn a_subject_reads_a_name_before_its_at_and_a_windows_path_after_it() {
        let root = Path::new(if cfg!(windows) { r"C:\r" } else { "/r" });
        let written = format!("Greet@{}:12", root.join("pkg").join("a.go").display());

        let asked = Asked::of(root, written);

        let (name, path, line) = asked.pinned.expect("a pinned subject");
        assert_eq!((name.as_str(), line), ("Greet", Some(12)));
        assert_eq!(path.replace('\\', "/"), "pkg/a.go");
    }
}
