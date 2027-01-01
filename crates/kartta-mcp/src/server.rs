use std::borrow::Cow;
use std::cell::Cell;
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use std::{fmt, iter};

use kartta::{
    CancelToken, ChangeQuery, Graph, Hit, Limits, OutsideImplementations, Region, Search,
    SegmentQuery, Selector, SiteQuery, SourceOptions, SymbolKind, TaskFile, TaskFiles,
    UnmatchedKind, ask_reading, is_parent, is_referent, nearest_definitions, selects_as_callers,
    suggestions,
};
use kartta_fs::{
    Case, EntryKind, Filter, FuzzyOptions, GlobOptions, GrepOptions, GroupSearch, Index, ListError,
    ListOptions, Patterns,
};
use kartta_legend::{Existing, find_existing};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, tool, tool_handler, tool_router};

use crate::config::{Config, ToolSet};
use crate::diff::{self, Changed};
use crate::languages::{CATALOG, echo};
use crate::llmxml::List;
use crate::params::{
    CallerRole, FileOutlineParams, FindCallPathParams, FindCalleesParams, FindCallersParams,
    FindExistingParams, FindFilesParams, FindImplementationsParams, FindImportersParams,
    FindReferencesParams, FindSymbolsParams, FindUnusedParams, GlobFilesParams, GrepParams,
    ImpactOfChangeParams, ImpactOfEditParams, IndexRootParams, IndexStatsParams, ListDirParams,
    Parameters, ReadDefinitionsParams, RefreshParams, TaskFilesParams,
};
use crate::paths::{self, GLOB_CHARACTERS, Wanted, held_file, held_prefix, relative};
use crate::render::{
    self, AMBIGUOUS_LISTED, CallersAsk, EditAsk, Elsewhere, Found, Graphless, ImportersAsk,
    NameDefinitions, NameMiss, PathAsk, Ranked, Read, SUGGESTIONS, Selection, SiteFilter,
    TypesUnder, Unbuilt, Unmatched, UnrecordedDefinitions, UnusedAsk, read_outline,
};
use crate::state::{GraphRow, INDEX_WAIT, Indexed, Request, Roots, Served, Unready};
use crate::update::{self, Notice, Told};

mod compact;

/// How many matching lines `grep` answers when the call names no cap.
const GREP_MATCHES: usize = 100;

/// How many bytes of a line `grep` answers: minified code puts a whole file on one line.
pub(crate) const GREP_LINE_BYTES: usize = 1024;

/// The largest file `grep` reads.
const GREP_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The most files one call reads to tell which languages spell the names it misses, for all those names together
/// ([ADR 4.104](/design-docs/adr/4.104-unrecorded-definitions.md)).
const MISS_FILES: usize = 1000;

/// What an unscoped `grep` leaves out when the call names no excludes: vendored and generated trees.
const GREP_EXCLUDES: [&str; 4] = ["**/vendor", "**/node_modules", "**/dist", "**/__pycache__"];

/// How deep `list_dir` lists when the call names no depth.
const LIST_DEPTH: usize = 1;

/// How many entries `list_dir` lists when the call names no cap.
const LIST_ENTRIES: usize = 1000;

/// The directories `list_dir` does not enter when the call names none: vendored and generated trees.
const LIST_COLLAPSED: [&str; 5] = ["vendor", "node_modules", "dist", "build", "__pycache__"];

/// How many paths `find_files` and `glob_files` list when the call names no cap.
const PATHS_LISTED: usize = 200;

/// How many hits `find_symbols` answers when the call names no limit.
const SYMBOLS: usize = 20;

/// How many files `task_files` answers when the call names no limit.
const TASK_FILES: usize = 20;

/// The fewest phrasings `find_existing` takes.
pub(crate) const PHRASINGS: usize = 3;

/// How many places `find_existing` lists when the call names no limit.
const PLACES: usize = 10;

/// How many places `find_existing` lists at most.
pub(crate) const MOST_PLACES: usize = 12;

/// How many names one `read_definitions` call reads at most.
const DEFINITION_NAMES: usize = 10;

/// How many definitions `read_definitions` answers per name when the call names no limit.
const DEFINITIONS: usize = 3;

/// How many lines of one definition `read_definitions` answers.
pub(crate) const SOURCE_LINES: usize = 500;

/// How many bytes of a line `read_definitions` answers.
pub(crate) const SOURCE_LINE_BYTES: usize = 1024;

/// How many implementors `find_implementations` lists.
const IMPLEMENTORS: usize = 500;

/// How many includes away `find_importers` follows the files that include a file when the call names no hops.
const IMPORTER_HOPS: u32 = 3;

/// How many importers `find_importers` lists, nearest first, when the call names no limit.
const IMPORTERS_LISTED: usize = 200;

/// How many calls long a chain `find_call_path` looks for when the call names no bound.
const PATH_HOPS: u32 = 8;

/// How many symbols a call path search reaches before it stops.
const PATH_MAX_SYMBOLS: usize = 20_000;

/// How many calls away `impact_of_edit` walks the callers a change reaches, and the files that include the file.
const IMPACT_DEPTH: u32 = 3;

/// How many symbols the walk over a changed symbol's callers reaches before it stops.
const IMPACT_MAX_SYMBOLS: usize = 500;

/// How many symbols, and how many files of each include list, `impact_of_edit` lists when the call names no limit.
const IMPACT_LISTED: usize = 10;

/// How many of each side of a symbol's direct calls `impact_of_edit` reads from the engine.
const IMPACT_CALLS: usize = 50;

/// How many changed symbols, and how many hotspots, `impact_of_change` lists when the call names no limit.
const CHANGE_LISTED: usize = 20;

/// How many direct callers or users of a changed symbol `impact_of_change` lists before it counts them by directory.
const CHANGE_CONSUMERS: usize = 30;

/// How many of the other symbols a name selects a symbol tool lists.
const CANDIDATES: usize = 5;

/// How many unused definitions `find_unused` lists when the call names no limit.
const UNUSED: usize = 50;

/// How many definitions `file_outline` lists, in source order, when the call names no limit.
const OUTLINE_LISTED: usize = 100;

/// How many hops `find_callers` walks when the call names none.
const CALLER_HOPS: u32 = 3;

/// How many symbols a walk over callers or callees reaches before it stops, the symbol it starts from included.
const CALLERS_MAX_SYMBOLS: usize = 500;

/// How many callers a `find_callers` match lists, nearest first, when the call names no limit.
const CALLERS_LISTED: usize = 100;

/// How many hops `find_callees` walks when the call names none: a body's callees fan out at every hop.
const CALLEE_HOPS: u32 = 1;

/// How many of the calls that bound nothing a `find_callees` match lists, in the order its walk met them, and of the
/// calls a `find_call_path` miss could not follow.
const CALLEES_UNRESOLVED: usize = 50;

/// The MCP server: the tools, over each repository root it indexes.
#[derive(Clone)]
pub struct Server {
    roots: Arc<Roots>,
    config: Arc<Config>,
    /// How long `index_root` waits for its build before it answers that the build is still running.
    index_wait: Duration,
    /// The notice of a newer release, once the update check learns of one.
    update: Arc<Notice>,
    /// The repository a compact call answers for unless it names another: the root the first
    /// [`Server::index_at_launch`] built, else the one [`Server::work_in`] took.
    launch: Arc<OnceLock<PathBuf>>,
    /// How long a compact call waits for the build of its repository before it answers that the build still runs.
    build_wait: Duration,
    /// The tools of [`Config::tools`].
    tool_router: ToolRouter<Self>,
}

impl fmt::Debug for Server {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Server")
            .field("roots", &self.roots)
            .field("config", &self.config)
            .field("index_wait", &self.index_wait)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// A server whose builds take `config`, with nothing indexed. Where [`Config::update_check`] names a file, a thread
    /// learns whether kartta released a newer `kartta-mcp`, and when it did, the first `index_root` answer and the
    /// first `index_stats` answer that names no root after that say so, and so does a line on stderr.
    #[must_use]
    pub fn with_config(config: Config) -> Self {
        Self::checking(config, update::SOURCE).0
    }

    /// A server whose builds take `config`, and the thread that asks `source` for the latest release, when `config`
    /// checks for one and the thread starts.
    fn checking(config: Config, source: &str) -> (Self, Option<std::thread::JoinHandle<()>>) {
        let update = Arc::new(Notice::default());
        let check = config
            .update_check
            .clone()
            .and_then(|kept| update::start(source.to_owned(), kept, Arc::clone(&update)));
        let tool_router = match config.tools {
            ToolSet::Explicit => lean(Self::tool_router()),
            ToolSet::Compact => Self::compact_router(),
        };
        let server = Self {
            roots: Arc::new(
                Roots::new(config.watch, config.max_roots)
                    .recording_documentation(config.tools == ToolSet::Explicit),
            ),
            config: Arc::new(config),
            index_wait: INDEX_WAIT,
            update,
            launch: Arc::default(),
            build_wait: compact::BUILD_WAIT,
            tool_router,
        };
        (server, check)
    }

    /// `answer`, and the notice of a newer release on a line of its own when no `told` answer carried it before.
    fn noticed(&self, answer: String, told: Told) -> String {
        match self.update.once(told) {
            Some(notice) => format!("{answer}\n{notice}"),
            None => answer,
        }
    }

    /// Starts building the index of `root` with every language, as `index_root` with no other argument does, and
    /// returns without waiting for it. A relative `root` is read against the working directory, and the root every call
    /// names is the absolute path it comes to. Until the build finishes, `index_stats` answers that it is building and
    /// every other query of the root answers an error saying so; an `index_root` of the same root joins it, and answers
    /// that it is still building once it has waited 30 s for it. The root of the first call is the repository the
    /// compact tools answer for unless a call names another, when no [`Server::work_in`] took that place first, and
    /// they wait for its build.
    ///
    /// The future it returns resolves once the build ends, to why it built no index, or `None` when it built one. The
    /// build runs whether or not the future is awaited.
    ///
    /// The build runs on the Tokio runtime's blocking threads, so this is called from within that runtime.
    pub fn index_at_launch(
        &self,
        root: PathBuf,
    ) -> impl Future<Output = Option<String>> + Send + 'static {
        let request = Request {
            root: std::path::absolute(&root).unwrap_or(root),
            languages: CATALOG.to_build(None),
            index_ignored: false,
        };
        self.launch.get_or_init(|| request.root.clone());
        let started = self.roots.start(request, self.config.build_options(false));
        async move {
            let mut outcome = match started {
                Ok(started) => started.outcome,
                Err(full) => return Some(full.into()),
            };
            outcome.wait_for(Option::is_some).await.map_or_else(
                |_| Some("the build stopped before it answered".to_owned()),
                |built| {
                    built
                        .as_ref()
                        .and_then(|built| built.as_ref().err().cloned())
                },
            )
        }
    }

    /// Takes the git repository that holds `dir`, the nearest directory at or above it with a `.git`, as the one a
    /// compact call answers for unless it names another, when no [`Server::index_at_launch`] took that place first.
    /// A relative `dir` is read against the working directory. It builds nothing: the first call that answers for the
    /// repository builds it. A `dir` in no git repository takes none, and a compact call that names no repository then
    /// answers how to name one.
    pub fn work_in(&self, dir: &std::path::Path) {
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned());
        if let Some(repository) = compact::top(&dir) {
            let _ = self.launch.set(repository);
        }
    }

    /// Answers a query from the index of `root` on a blocking thread, and on the index's own threads.
    async fn answer<F>(&self, root: &str, answer: F) -> Result<String, String>
    where
        F: FnOnce(&Indexed) -> Result<String, String> + Send + 'static,
    {
        query(self.roots.current(root)?, "refresh", answer).await
    }
}

/// `router` with each tool's input schema cut to what an argument needs: the `$schema` line, the same on every tool,
/// and each `"default": null` of an optional parameter, whose type already admits null outside `required`.
fn lean(mut router: ToolRouter<Server>) -> ToolRouter<Server> {
    for route in router.map.values_mut() {
        let schema = Arc::make_mut(&mut route.attr.input_schema);
        schema.remove("$schema");
        schema.values_mut().for_each(drop_null_defaults);
    }
    router
}

/// Removes every `"default": null` inside `value`.
fn drop_null_defaults(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            if object
                .get("default")
                .is_some_and(serde_json::Value::is_null)
            {
                object.remove("default");
            }
            object.values_mut().for_each(drop_null_defaults);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(drop_null_defaults),
        _ => {}
    }
}

/// Answers a query as [`answer_from`] does. While the index does not follow its tree, the answer, an error included,
/// ends with a line that says so and names `reread`, the call that reads the tree again.
async fn query<F>(served: Arc<Served>, reread: &'static str, answer: F) -> Result<String, String>
where
    F: FnOnce(&Indexed) -> Result<String, String> + Send + 'static,
{
    answer_from(served, move |indexed| {
        let answered = answer(indexed);
        if indexed.watch.off.is_none() {
            return answered;
        }
        let ended = |mut text: String| {
            text.push_str(
                "\nthe index does not follow the tree, so what changed since it last read the tree is missing here - \
                 call ",
            );
            text.push_str(reread);
            text
        };
        answered.map(ended).map_err(ended)
    })
    .await
}

/// Answers a query from `served` on a blocking thread, and on the index's own threads.
async fn answer_from<F>(served: Arc<Served>, answer: F) -> Result<String, String>
where
    F: FnOnce(&Indexed) -> Result<String, String> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let indexed = served.read()?;
        indexed.engine.index().on_threads(|| answer(&indexed))
    })
    .await
    .map_err(|error| format!("the query stopped before it answered: {error}"))?
}

/// The `index_stats` answer of `indexed`, how the calls of each graph bind included when `coverage` is set.
fn stats(indexed: &Indexed, coverage: bool) -> String {
    let coverage = if coverage {
        indexed.engine.resolution(0)
    } else {
        Vec::new()
    };
    render::index(indexed, &coverage)
}

/// Awaits what `answering` answers, cancelling the token it was handed once `stop` resolves first. The answer is still
/// awaited after the cancel: work on a blocking thread ends only when it notices the token.
async fn stop_on<A: Future>(
    stop: impl Future<Output = ()>,
    answering: impl FnOnce(CancelToken) -> A,
) -> A::Output {
    let cancel = CancelToken::new();
    let mut answering = pin!(answering(cancel.clone()));
    tokio::select! {
        answered = &mut answering => answered,
        () = stop => {
            cancel.cancel();
            answering.await
        }
    }
}

/// A definition a name selects in one family's graph, and how near it sits.
type Nearest<'g> = (&'g str, kartta::Found<'g>);

/// What a name selects of the definitions `read_definitions` reads: how many there are, the nearest it answers with
/// their text, the next nearest after those, and the reading it was answered for when it selects none as written.
#[derive(Debug)]
struct Selected<'g> {
    total: usize,
    shown: Vec<Nearest<'g>>,
    others: Vec<Nearest<'g>>,
    read_as: Option<String>,
}

/// The definitions `written` selects in the `searched` graphs, read as [`ask_reading`] reads a name: each graph's
/// nearest to the file `from` as [`Graph::definitions`] ranks them, merged as [`nearest_definitions`] merges them,
/// the first `shown` of them and as many after those as the selector's candidate limit lists.
fn selected_definitions<'g>(
    searched: &[(&'g str, &'g Graph)],
    written: Selector<'_>,
    from: Option<&str>,
    shown: usize,
) -> Selected<'g> {
    let read = shown.saturating_add(written.candidate_limit);
    let (selecting, [read_as]) = ask_reading(
        searched.iter().copied(),
        [written],
        |_| true,
        |(family, graph), [named]| {
            let definitions = graph.definitions(named, from, read);
            (definitions.total > 0).then_some((family, definitions))
        },
    );
    let total = selecting
        .iter()
        .map(|(_, definitions)| definitions.total)
        .sum();
    let mut found = nearest_definitions(selecting, read);
    let others = found.split_off(shown.min(found.len()));
    Selected {
        total,
        shown: found,
        others,
        read_as,
    }
}

/// The family graphs a query filtered by `languages` searches, in the engine's order.
fn selected<'g>(indexed: &'g Indexed, languages: Option<&[String]>) -> Vec<(&'g str, &'g Graph)> {
    indexed
        .engine
        .graphs()
        .filter(|(family, _)| CATALOG.selects(languages, family))
        .collect()
}

/// The phrasings of `given` that hold a word to search for, or what `find_existing` needs when they are fewer than
/// [`PHRASINGS`].
fn worded(mut given: Vec<String>) -> Result<Vec<String>, String> {
    given.retain(|phrasing| phrasing.contains(char::is_alphanumeric));
    if given.len() < PHRASINGS {
        return Err(format!(
            "find_existing needs phrasings, a list of at least {PHRASINGS} descriptions of what the code does, each in \
             other words"
        ));
    }
    Ok(given)
}

/// The best places of the code that may already serve the need `phrasings` describe: `limit` of them, or [`PLACES`]
/// when it is `None`, and [`MOST_PLACES`] at most.
fn existing<'i>(
    indexed: &'i Indexed,
    phrasings: &[String],
    limit: Option<NonZeroUsize>,
) -> Result<Existing<'i>, String> {
    let documentation = indexed
        .documentation
        .as_ref()
        .map_err(|reason| format!("find_existing has no documentation to search: {reason}"))?;
    let phrasings: Vec<&str> = phrasings.iter().map(String::as_str).collect();
    let limit = limit.map_or(PLACES, NonZeroUsize::get).min(MOST_PLACES);
    find_existing(&indexed.engine, documentation, &phrasings, limit).map_err(|error| {
        format!("find_existing cannot use the documentation it keeps on disk: {error}")
    })
}

/// The files the `searched` graphs rank for `task`, at most `limit`: each graph's best files outside test code,
/// then its test files, merged across the graphs by their scores as each graph gives them.
fn ranked_files<'g>(searched: &[(&'g str, &'g Graph)], task: &str, limit: usize) -> Ranked<'g> {
    let answers: Vec<(&str, TaskFiles<'_>)> = (searched.iter())
        .map(|&(family, graph)| (family, sources_first(graph, task, limit)))
        .collect();
    let total = answers.iter().map(|(_, found)| found.total).sum();
    let unmatched = (answers.split_first()).map_or_else(Vec::new, |((_, first), rest)| {
        (first.unmatched_words.iter())
            .filter(|word| {
                rest.iter()
                    .all(|(_, found)| found.unmatched_words.contains(word))
            })
            .cloned()
            .collect()
    });
    let (words, dropped_words) = (answers.first()).map_or((Vec::new(), 0), |(_, found)| {
        (found.words.clone(), found.dropped_words)
    });
    let mut files: Vec<(&str, TaskFile<'_>)> = (answers.into_iter())
        .flat_map(|(family, found)| found.files.into_iter().map(move |file| (family, file)))
        .collect();
    files.sort_by(|(_, left), (_, right)| {
        (left.test.cmp(&right.test))
            .then(right.score.total_cmp(&left.score))
            .then(left.path.cmp(right.path))
    });
    files.truncate(limit);
    Ranked {
        files,
        total,
        words,
        unmatched,
        dropped_words,
        searched: !searched.is_empty(),
    }
}

/// `graph`'s files ranked for `task`, as many as it takes to hold `limit` outside test code, or all it ranks.
fn sources_first<'g>(graph: &'g Graph, task: &str, limit: usize) -> TaskFiles<'g> {
    let mut asked = limit;
    loop {
        let found = graph.task_files(task, asked);
        let sources = found.files.iter().filter(|file| !file.test).count();
        if sources >= limit || found.files.len() >= found.total {
            return found;
        }
        asked = asked.saturating_mul(2);
    }
}

/// Compiles a list of globs, or `None` for an empty one.
fn globs(patterns: &[String]) -> Result<Option<Filter>, String> {
    if patterns.is_empty() {
        return Ok(None);
    }
    Filter::new(patterns)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// The tool error for a `parameter` whose name is blank: it names no definition, and a miss would suggest the shortest
/// names the index holds.
fn named(parameter: &str, name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err(format!(
            "{parameter} is blank - pass a symbol's name; find_symbols finds one from a word of it"
        ));
    }
    Ok(())
}

/// What a selector that picked no symbol in the graphs a query searched matches instead, among the definitions of
/// the kinds `selects` takes: what [`kartta::unmatched`] finds, or else the close alternatives a search finds.
fn unmatched<'g>(
    searched: &[(&'g str, &'g Graph)],
    selector: Selector<'_>,
    selects: fn(SymbolKind) -> bool,
) -> Unmatched<'g> {
    kartta::unmatched(searched.iter().copied(), selector, selects, SUGGESTIONS).map_or_else(
        || {
            Unmatched::Suggested(suggestions(
                searched.iter().copied(),
                selector.name,
                SUGGESTIONS,
            ))
        },
        Unmatched::Named,
    )
}

/// What the names of one call that select no symbol answer, the files read to say so bounded for them all.
struct Misses<'g> {
    indexed: &'g Indexed,
    /// How many files the call may still read, of the [`MISS_FILES`] it starts with.
    files_left: Cell<usize>,
}

impl<'g> Misses<'g> {
    const fn of(indexed: &'g Indexed) -> Self {
        Self {
            indexed,
            files_left: Cell::new(MISS_FILES),
        }
    }

    /// What a selector that picked no symbol of the kinds `selects` takes answers: what [`unmatched`] finds it
    /// matches instead, and the graphs [`Self::unrecorded_definitions`] finds may leave out what it names.
    fn name(
        &self,
        searched: &[(&'g str, &'g Graph)],
        selector: Selector<'_>,
        selects: fn(SymbolKind) -> bool,
    ) -> NameMiss<'g> {
        NameMiss {
            unmatched: unmatched(searched, selector, selects),
            unrecorded_definitions: self.unrecorded_definitions(searched, selector),
        }
    }

    /// The `searched` graphs whose language
    /// [leaves kinds of definition out](kartta::Conventions::unrecorded_definitions) and of whose files one under
    /// `selector`'s path prefix spells the last word of its name, where no definition there has the name. One search
    /// opens the files the content index narrows it to, each graph's until one spells the word, and none past the
    /// [`MISS_FILES`] of the call, so a graph whose first such file lies past them is missing. Empty where the index
    /// cannot narrow it: for a word under three bytes, and for an index built without one.
    fn unrecorded_definitions(
        &self,
        searched: &[(&'g str, &'g Graph)],
        selector: Selector<'_>,
    ) -> Vec<UnrecordedDefinitions<'g>> {
        let silent: Vec<(&str, &'static str)> = (searched.iter())
            .filter_map(|&(family, graph)| {
                Some((family, graph.conventions().unrecorded_definitions?))
            })
            .collect();
        let placed = selector.with_line(None);
        let defined =
            || (searched.iter()).any(|(_, graph)| graph.definitions(placed, None, 0).total > 0);
        if silent.is_empty() || self.files_left.get() == 0 || defined() {
            return Vec::new();
        }
        let word = (selector.name)
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        let Ok(pattern) = Patterns::new([format!(r"\b{word}\b")], Case::Sensitive) else {
            return Vec::new();
        };
        let families = silent.iter().map(|&(family, _)| family).collect();
        let mut search = GroupSearch::new(families, self.files_left.get(), GREP_FILE_BYTES);
        let engine = &self.indexed.engine;
        let _ = engine.index().search_groups(&pattern, &mut search, |path| {
            let (family, _) = (placed.admits(path, 0)).then(|| engine.graph_of(path))??;
            Some(family)
        });
        self.files_left.set(search.files_left);
        (silent.into_iter())
            .filter(|(family, _)| !search.open.contains(family))
            .map(|(family, kinds)| UnrecordedDefinitions {
                family,
                kinds,
                spelled: Some(word.to_owned()),
            })
            .collect()
    }
}

/// The types of the `searched` graphs that name `selector`'s name as a parent no graph holds a type of, those in files
/// under `under`, every file for `None`, at most [`IMPLEMENTORS`] in all, those of the graphs that list none and hold
/// no namesake left out, and how many types `under` left out; `instead` is what the name names in place of a type.
/// Empty for a selector a path prefix or a line narrows, which look among the name's definitions, and for a name some
/// type of the graphs is named.
fn outside_graph<'g>(
    searched: &[(&'g str, &'g Graph)],
    selector: Selector<'_>,
    instead: Option<&kartta::Unmatched<'_>>,
    under: Option<&str>,
) -> (Vec<(&'g str, OutsideImplementations<'g>)>, usize) {
    let names_no_type = instead.is_none_or(|instead| {
        matches!(
            instead.kind,
            UnmatchedKind::OneEdit | UnmatchedKind::OtherKind
        )
    });
    if !names_no_type || selector.path_prefix.is_some() || selector.line.is_some() {
        return (Vec::new(), 0);
    }
    let mut room = IMPLEMENTORS;
    let mut excluded = 0;
    let mut outside = Vec::new();
    for &(family, graph) in searched {
        let limit = under.map_or(room, |_| usize::MAX);
        let mut found = graph.implementations_outside(selector.name, limit);
        if found.total > 0 || found.namesakes > 0 {
            excluded += kept_under(&mut found.found, |symbol| symbol.file, under, room);
            room -= found.found.len();
            outside.push((family, found));
        }
    }
    if outside.iter().all(|(_, found)| found.total == 0) {
        return (Vec::new(), 0);
    }
    (outside, excluded)
}

/// The `find_implementations` answer for a name that selects a method and no type of the graphs `searched`: the methods
/// that override or implement it, those in files under `types_under`, at most [`IMPLEMENTORS`] of them, and the types
/// below its own type that the answer cannot list, as the implementations of that type name them; `None` where the name
/// selects no method either.
fn overrides(
    searched: &[(&str, &Graph)],
    ask: &CallersAsk<'_>,
    types_under: Option<&str>,
) -> Option<String> {
    let limit = types_under.map_or(IMPLEMENTORS, |_| usize::MAX);
    let (found, [read_as]) = ask_reading(
        searched.iter().copied(),
        [ask.selector],
        |kind| kind == SymbolKind::Method,
        |(family, graph), [named]| Some((family, graph, graph.overrides(named, u32::MAX, limit)?)),
    );
    if found.is_empty() {
        return None;
    }
    let owners: Vec<_> = (found.iter())
        .filter_map(|(family, graph, overrides)| {
            let owner = overrides.owner?;
            let pinned = Selector::new(owner.qualified_name, Some(owner.file))
                .with_line(Some(owner.line))
                .with_candidate_limit(0);
            Some((*family, graph.implementations(pinned, u32::MAX, 0)?))
        })
        .collect();
    let mut found: Vec<_> = (found.into_iter())
        .map(|(family, _, overrides)| (family, overrides))
        .collect();
    let mut room = IMPLEMENTORS;
    let mut excluded = 0;
    for (_, overrides) in &mut found {
        excluded += kept_under(
            &mut overrides.found,
            |method| method.symbol.file,
            types_under,
            room,
        );
        room -= overrides.found.len();
    }
    let ask = CallersAsk {
        read_as: read_as.as_deref(),
        ..*ask
    };
    let listed = TypesUnder {
        under: types_under,
        excluded,
    };
    Some(render::overrides(&ask, listed, &found, &owners))
}

/// Keeps the types of `found` in files under `under`, every one for `None`, then the first `room` of those; how many
/// `under` left out.
fn kept_under<T>(
    found: &mut Vec<T>,
    file: impl Fn(&T) -> &str,
    under: Option<&str>,
    room: usize,
) -> usize {
    let before = found.len();
    if let Some(under) = under {
        found.retain(|kept| file(kept).starts_with(under));
    }
    let excluded = before - found.len();
    found.truncate(room);
    excluded
}

#[tool_router]
impl Server {
    #[tool(
        annotations(idempotent_hint = true),
        description = "Build the code index of a repository root: every unignored or tracked file, for the file \
                       tools, and a code graph per language of its symbols, calls, uses and includes. Call it when \
                       index_stats shows no index of the root; every other tool errors on a root without one. A build \
                       at 2 threads takes about a minute on 170,000 files; one not done after 30 s answers \
                       status=\"building\", with behind= naming the root whose build it waits for, and goes on - call \
                       index_stats until it answers the index. The server holds \
                       up to KARTTA_MAX_ROOTS roots (4 by default); a build past them drops a failed root, else the \
                       root asked least recently that is not building, and names it. Building a held root with other \
                       languages or index_ignored replaces its index, and a build of the same root, languages and \
                       index_ignored already under way is waited for, not repeated. It answers the <index> envelope \
                       index_stats describes."
    )]
    async fn index_root(
        &self,
        Parameters(p): Parameters<IndexRootParams>,
    ) -> Result<String, String> {
        let told = |text| self.noticed(text, Told::IndexRoot);
        self.index_root_answer(p).await.map(told).map_err(told)
    }

    /// The `index_root` answer of `p`, an error included, before the notice of a newer release.
    async fn index_root_answer(&self, p: IndexRootParams) -> Result<String, String> {
        CATALOG.check(p.languages.as_deref())?;
        let root = PathBuf::from(&p.root);
        if !root.is_absolute() {
            return Err(format!(
                "the root {:?} is not an absolute path - pass the repository's absolute path",
                p.root
            ));
        }
        let root = tokio::task::spawn_blocking(move || match std::fs::read_dir(&root) {
            Ok(_) => Ok(root),
            Err(error) => Err(format!(
                "cannot index {}: {error} - pass the absolute path of a readable directory",
                root.display()
            )),
        })
        .await
        .map_err(|error| format!("the root check stopped before it answered: {error}"))??;
        let index_ignored = p.index_ignored.unwrap_or_default();
        let mut request = Request {
            root,
            languages: CATALOG.to_build(p.languages.as_deref()),
            index_ignored,
        };
        let started = self
            .roots
            .start(request.clone(), self.config.build_options(index_ignored))?;
        request.root = started.root;
        let mut outcome = started.outcome;
        let answer = async {
            let waited = tokio::time::timeout(self.index_wait, outcome.wait_for(Option::is_some))
                .await
                .map(|built| built.map(|built| built.clone()));
            if waited.is_err()
                && let Some(building) = self.roots.building(&request)
            {
                return Ok(render::unready(&building));
            }
            let built = match waited {
                Ok(built) => built,
                Err(_) => outcome
                    .wait_for(Option::is_some)
                    .await
                    .map(|built| built.clone()),
            }
            .map_err(|_| "the build stopped before it answered".to_owned())?;
            let served = built.ok_or_else(|| "the build answered nothing".to_owned())??;
            answer_from(served, |indexed| Ok(render::index(indexed, &[]))).await
        }
        .await;
        let Some(dropped) = started.dropped.map(|dropped| dropped.note()) else {
            return answer;
        };
        answer
            .map(|answer| format!("{answer}\n{dropped}"))
            .map_err(|error| format!("{error}\n{dropped}"))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Show what the index of a root holds: its files, and per language the files, symbols, calls, \
                       uses and includes, with files_without_symbols (an unsupported dialect or a failed parse) and \
                       unheld (binary or unreadable files) where some yielded none. Use it to tell an empty answer \
                       from missing coverage, and for the language names the languages parameters take. Without a root \
                       it lists every root the server holds, built, building, failed or broken. watch=\"off: \
                       <reason>\" means answers keep the tree as the index last read it until refresh runs; gitignore= \
                       says which ignore rules applied. With coverage=true it adds per language how many call sites \
                       bound a definition, how surely, and why the rest bound none, to tell \"no callers\" from a \
                       language the graph binds poorly. A <pruned_worktree/> is a git worktree inside the root that \
                       the index holds empty: index_root of the root joined with its path indexes it."
    )]
    async fn index_stats(
        &self,
        Parameters(p): Parameters<IndexStatsParams>,
    ) -> Result<String, String> {
        let coverage = p.coverage.unwrap_or_default();
        let held = p
            .root
            .as_ref()
            .map_or_else(|| self.roots.listed(), |root| vec![self.roots.served(root)]);
        let mut answers = Vec::with_capacity(held.len());
        for held in held {
            answers.push(match held {
                Ok(served) => {
                    let asked = Arc::clone(&served);
                    match answer_from(served, move |indexed| Ok(stats(indexed, coverage))).await {
                        Ok(answer) => answer,
                        Err(error) if p.root.is_none() => render::broken(asked.root(), &error),
                        Err(error) => return Err(error),
                    }
                }
                Err(Unready::Unheld(miss)) => return Err(miss),
                Err(unready) => render::unready(&unready),
            });
        }
        Ok(if p.root.is_some() {
            answers.concat()
        } else {
            self.noticed(render::roots(answers), Told::Roots)
        })
    }

    #[tool(
        annotations(idempotent_hint = true),
        description = "Bring the index up to date after files changed on disk: call it when index_stats shows watch \
                       off, or after a change where notifications do not reach, such as a network mount or a container \
                       bind mount. While watch=\"following\" the index does this by itself. Pass the paths that \
                       changed, or omit them to check the whole tree. The <refresh> envelope counts what it walked, \
                       added, removed, parsed again and resolved again; widened= says the paths named came to more \
                       parts than it walks apart, so it walked the tree."
    )]
    async fn refresh(&self, Parameters(p): Parameters<RefreshParams>) -> Result<String, String> {
        let paths = p.paths.unwrap_or_default();
        let served = self.roots.current(&p.root)?;
        tokio::task::spawn_blocking(move || {
            served
                .refresh(paths.iter().map(String::as_str))
                .map(|refreshed| render::refresh(&refreshed))
        })
        .await
        .map_err(|error| {
            format!("the refresh stopped before it answered: {error} - call index_root to build the index again")
        })?
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Find files by a fuzzy match of their paths: the pattern's characters in order, gaps allowed, \
                       file names ranked above directories (\"serv\" finds pkg/service.go). Use it to locate a file by \
                       part of its name or path; it covers every indexed file, configs and docs included. To list \
                       files by pattern, use glob_files. It answers repo-relative paths, best first, one a line, in \
                       the form every file parameter takes, and a list max_results cut ends with a line counting every \
                       match. A path holding a control character or opening with a quote or a parenthesis is written \
                       quoted with backslash escapes: unquote it for a file parameter."
    )]
    async fn find_files(
        &self,
        Parameters(p): Parameters<FindFilesParams>,
    ) -> Result<String, String> {
        if p.pattern.split_whitespace().next().is_none() {
            return Err(
                "pattern is required - to list files by glob alone, use glob_files".to_owned(),
            );
        }
        let includes = globs(p.includes.as_deref().unwrap_or_default())?;
        let excludes = globs(p.excludes.as_deref().unwrap_or_default())?;
        self.answer(&p.root, move |indexed| {
            let index = indexed.engine.index();
            let mut options = FuzzyOptions::default().limit(p.max_results.unwrap_or(PATHS_LISTED));
            if let Some(includes) = &includes {
                options = options.filter(includes);
            }
            if let Some(excludes) = &excludes {
                options = options.exclude(excludes);
            }
            let ranked = index.fuzzy(&p.pattern, &options);
            let mut paths = index.paths();
            let mut listed = List::default();
            for found in ranked.items() {
                listed.push(paths.get(found.position));
            }
            let includes = Selection {
                index,
                globs: p.includes.as_deref().unwrap_or_default(),
            };
            let cut = ranked
                .matched()
                .is_some_and(|matched| matched > listed.len());
            let mut answer = render::paths(&p.pattern, listed, ranked.matched(), &includes);
            if cut && p.max_results.is_none() {
                render::default_cut(&mut answer, PATHS_LISTED);
            }
            Ok(answer)
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "List the indexed files that match glob patterns, in path order: every .go file, everything \
                       under src/, the tree minus vendored code. Use it when the set of files is the answer; to find \
                       one file by name, use find_files. It answers repo-relative paths, one a line, quoted as \
                       find_files quotes them. A list max_results cut ends with a line counting every match."
    )]
    async fn glob_files(
        &self,
        Parameters(p): Parameters<GlobFilesParams>,
    ) -> Result<String, String> {
        if p.globs.is_empty() {
            return Err(
                "globs is required and must be non-empty - pass [\"**\"] to list the whole tree"
                    .to_owned(),
            );
        }
        let filter = Filter::new(&p.globs).map_err(|error| error.to_string())?;
        let excludes = globs(p.excludes.as_deref().unwrap_or_default())?;
        self.answer(&p.root, move |indexed| {
            let index = indexed.engine.index();
            let mut options = GlobOptions::default().limit(p.max_results.unwrap_or(PATHS_LISTED));
            if let Some(excludes) = &excludes {
                options = options.exclude(excludes);
            }
            let found = index.glob(&filter, &options);
            let globs = Selection {
                index,
                globs: &p.globs,
            };
            let mut answer = render::globbed(&globs, &found);
            if found.truncated() && p.max_results.is_none() {
                render::default_cut(&mut answer, PATHS_LISTED);
            }
            Ok(answer)
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Search file contents line by line with regular expressions: pull the exact lines that show how \
                       code behaves, or find every textual occurrence of a name or a string. For definitions use \
                       find_symbols, for call sites find_callers: grep finds text, not structure. An unscoped search \
                       skips vendored and generated trees (see excludes). It answers one <file path=..> block per \
                       matched file with NUMBER:text lines, at most max_results matches in path order; unsearched= \
                       counts the files the cap left out. A word naming a definition opens with its <symbol> \
                       counts. Binary files and files over 4 MiB are skipped and counted, and unreadable files are \
                       listed in <failures>. Each file is read as it is now, but the set of files is the tree as the \
                       index last read it: a file added since is missing until a refresh."
    )]
    async fn grep(
        &self,
        Parameters(p): Parameters<GrepParams>,
        request: RequestContext<RoleServer>,
    ) -> Result<String, String> {
        if p.patterns.iter().all(|pattern| pattern.trim().is_empty()) {
            return Err("patterns needs at least one non-blank pattern".to_owned());
        }
        let case = if p.case_insensitive.unwrap_or(false) {
            Case::Insensitive
        } else {
            Case::Sensitive
        };
        let patterns = Patterns::new(&p.patterns, case).map_err(|error| error.to_string())?;
        let includes = globs(p.includes.as_deref().unwrap_or_default())?;
        let excludes = match &p.excludes {
            Some(excludes) => globs(excludes)?,
            None if includes.is_none() => {
                Some(Filter::new(GREP_EXCLUDES).map_err(|error| error.to_string())?)
            }
            None => None,
        };
        let context_lines = p.context_lines.unwrap_or_default();
        stop_on(request.ct.cancelled(), |cancel| {
            self.answer(&p.root, move |indexed| {
                let index = indexed.engine.index();
                let mut options = GrepOptions::default()
                    .context(render::grep_context(context_lines))
                    .limit(p.max_results.map_or(GREP_MATCHES, NonZeroUsize::get))
                    .max_line_bytes(GREP_LINE_BYTES)
                    .max_file_bytes(GREP_FILE_BYTES)
                    .cancel(&cancel);
                if let Some(includes) = &includes {
                    options = options.filter(includes);
                }
                if let Some(excludes) = &excludes {
                    options = options.exclude(excludes);
                }
                let matches = index.grep(&patterns, &options);
                let includes = Selection {
                    index,
                    globs: p.includes.as_deref().unwrap_or_default(),
                };
                let shape = render::GrepShape {
                    context_lines,
                    engine: &indexed.engine,
                    enclosing: p.enclosing.unwrap_or(false),
                };
                Ok(render::grep(&p.patterns, &matches, &includes, shape))
            })
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "List one directory's entries from the index: subdirectories, files with their byte sizes, and \
                       symlinks with their targets. Use it when the entries of one directory are the answer: what a \
                       package holds, whether a test sits beside a module. find_files finds one file by name; \
                       glob_files lists by pattern across the tree. It lists the immediate children unless max_depth \
                       asks for more, and does not descend into vendored and generated directories (see excludes); a \
                       directory it did not enter carries unlisted=, the entries beneath it. The entries are what the \
                       index's walk saw; a file's size is read from disk."
    )]
    async fn list_dir(&self, Parameters(p): Parameters<ListDirParams>) -> Result<String, String> {
        let names = p
            .excludes
            .unwrap_or_else(|| LIST_COLLAPSED.map(str::to_owned).to_vec());
        let dotfiles = if p.skip_dotfiles.unwrap_or(false) {
            Some(Filter::new(["**/.*"]).map_err(|error| error.to_string())?)
        } else {
            None
        };
        let path = p.path.unwrap_or_default();
        let asked = relative(&path);
        let dir = match asked.trim_end_matches('/') {
            "" if asked.starts_with('/') => asked.into_owned(),
            "." => String::new(),
            dir => dir.to_owned(),
        };
        self.answer(&p.root, move |indexed| {
            let index = indexed.engine.index();
            let collapse = globs(&collapsed(index, &names)?)?;
            let mut options = ListOptions::default()
                .depth(p.max_depth.map_or(LIST_DEPTH, NonZeroUsize::get))
                .limit(p.max_entries.map_or(LIST_ENTRIES, NonZeroUsize::get));
            if let Some(collapse) = &collapse {
                options = options.collapse(collapse);
            }
            if let Some(dotfiles) = &dotfiles {
                options = options.exclude(dotfiles);
            }
            let listing = index
                .list(&dir, &options)
                .map_err(|error| match error {
                    ListError::NotFound { .. } => {
                        paths::unheld(index, &dir, Wanted::Dir, ToolSet::Explicit)
                    }
                    ListError::NotADirectory { .. } => format!("{error} - list its parent directory instead"),
                    error => format!(
                        "{error} - pass a repo-relative directory path as printed by find_files; \".\" lists the root"
                    ),
                })?;
            Ok(render::dir(&dir, &listing))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Find where symbols are defined, by keywords matched against the words of their names and file \
                       paths, and the exact name the other tools take. It answers ranked <hit/> records with name, qn, \
                       owner, kind, lang, loc and sig, a hit named the query first and generated or vendored code \
                       last. Only when no keyword matches does it answer fuzzy=true hits, names holding the query's \
                       characters in order. A hitless answer names the query words no definition holds and the \
                       searched languages whose files yielded no symbols: missing coverage, not absence."
    )]
    async fn find_symbols(
        &self,
        Parameters(p): Parameters<FindSymbolsParams>,
    ) -> Result<String, String> {
        if p.query.trim().is_empty() {
            return Err(
                "query is blank - pass a word of a symbol's name or of its file's path".to_owned(),
            );
        }
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let limit = p.limit.map_or(SYMBOLS, NonZeroUsize::get);
            let searched = selected(indexed, p.languages.as_deref());
            // constraint: fill-up hits answer only a query no graph holds a keyword match for, so each graph reads
            // every name for them only then, and no fill-up hit takes a keyword match's place under the limit
            let mut searches: Vec<(&str, Search<'_>)> = searched
                .iter()
                .map(|&(family, graph)| (family, graph.search_words(&p.query, limit)))
                .collect();
            let keyword: usize = searches.iter().map(|(_, search)| search.total).sum();
            let fuzzy = keyword == 0;
            if fuzzy {
                searches = searched
                    .iter()
                    .map(|&(family, graph)| (family, graph.search(&p.query, limit)))
                    .collect();
            }
            let matched = if fuzzy {
                searches
                    .iter()
                    .map(|(_, search)| search.fuzzy_total.unwrap_or(0))
                    .sum()
            } else {
                keyword
            };
            let dropped_words = searches
                .iter()
                .map(|(_, search)| search.dropped_words)
                .max()
                .unwrap_or(0);
            let unmatched = searches
                .split_first()
                .map_or_else(Vec::new, |((_, first), rest)| {
                    first
                        .unmatched_words
                        .iter()
                        .filter(|word| {
                            rest.iter()
                                .all(|(_, search)| search.unmatched_words.contains(word))
                        })
                        .cloned()
                        .collect()
                });
            let one_edit = if unmatched.is_empty() {
                None
            } else {
                let query = Selector::new(&p.query, None);
                kartta::unmatched(searched.iter().copied(), query, |_| true, SUGGESTIONS)
                    .filter(|near| near.kind == UnmatchedKind::OneEdit)
            };
            let suggested = one_edit
                .as_ref()
                .map_or(&[][..], |near| near.listed.as_slice());
            let mut hits: Vec<(&str, Hit<'_>)> = searches
                .into_iter()
                .flat_map(|(family, search)| search.hits.into_iter().map(move |hit| (family, hit)))
                .collect();
            let listed = hits.len();
            hits.retain(|&(family, hit)| !suggested.contains(&(family, hit.definition)));
            let repeated = listed - hits.len();
            hits.sort_by(|left, right| right.1.score.total_cmp(&left.1.score));
            hits.truncate(limit);
            let rows = if hits.is_empty() && repeated == 0 {
                indexed.graphs()
            } else {
                Vec::new()
            };
            let coverage: Vec<&GraphRow> = rows
                .iter()
                .filter(|row| row.files_without_symbols > 0)
                .filter(|row| searched.iter().any(|(family, _)| *family == row.family))
                .collect();
            let found = Found {
                hits,
                matched,
                fuzzy,
                suggested: repeated,
                unmatched,
                dropped_words,
                one_edit,
                built: indexed.languages.as_deref(),
            };
            Ok(render::hits(
                &p.query,
                p.languages.as_deref().map(echo).as_deref(),
                &found,
                &coverage,
            ))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Rank the files a change described in words concerns - a task, an issue title, a commit \
                       subject - where find_symbols takes a name. A file scores by BM25 over the words of its \
                       definitions' names, its path and the names it calls, uses and includes; no body, comment or \
                       history is read, so grep for a task worded unlike its code. Files outside test code come \
                       first, then test files (role=test), each listing up to 3 of its symbols outside test code \
                       that hold the most task words. Words under 3 characters, common English words and words past \
                       the 16th (dropped_words=) are not looked for; unmatched= names those no file holds."
    )]
    async fn task_files(
        &self,
        Parameters(p): Parameters<TaskFilesParams>,
    ) -> Result<String, String> {
        if p.task.trim().is_empty() {
            return Err(
                "task is blank - describe the change in words, e.g. a commit subject".to_owned(),
            );
        }
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let limit = p.limit.map_or(TASK_FILES, NonZeroUsize::get);
            let searched = selected(indexed, p.languages.as_deref());
            let ranked = ranked_files(&searched, &p.task, limit);
            Ok(render::task_files(
                p.languages.as_deref().map(echo).as_deref(),
                &ranked,
            ))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Before you write a helper, type or package: find code that may already do it, by what it does; \
                       find_symbols takes a name. Ranked by the words of names, paths and documentation: a \
                       <place> per package or file, best first, vendored last, with its best symbols, doc= the first \
                       line of its documentation. definitions= counts the symbols sharing a word with the \
                       phrasings. Test and generated code is never listed."
    )]
    async fn find_existing(
        &self,
        Parameters(p): Parameters<FindExistingParams>,
    ) -> Result<String, String> {
        let phrasings = worded(p.phrasings)?;
        self.answer(&p.root, move |indexed| {
            let existing = existing(indexed, &phrasings, p.limit)?;
            Ok(render::existing(&existing, indexed.languages.as_deref()))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Read the source of named definitions - functions, methods, types - several names in one call: \
                       \"show me X\" without a search and a read of a guessed range. Each <name> holds its definitions \
                       nearest first, each body numbered from the doc comment above it to its last line, at most 500 \
                       lines, fewer where the answer would pass 40,000 bytes. The body is read at call time at the \
                       span the index last read, and resized=true marks a file that changed since. A name \
                       nothing defines answers total=\"0\" with close alternatives; past the limit, <candidate/> \
                       records locate the next nearest."
    )]
    async fn read_definitions(
        &self,
        Parameters(p): Parameters<ReadDefinitionsParams>,
    ) -> Result<String, String> {
        if p.names.is_empty() {
            return Err("names is empty; pass at least one definition name".to_owned());
        }
        if p.names.len() > DEFINITION_NAMES {
            return Err(format!(
                "names must list at most {DEFINITION_NAMES} names (got {}); split the list",
                p.names.len()
            ));
        }
        if p.names.iter().any(|name| name.trim().is_empty()) {
            return Err("names must not contain a blank name".to_owned());
        }
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let limit = p.limit.map_or(DEFINITIONS, NonZeroUsize::get);
            let from = p
                .from
                .as_deref()
                .map(|from| held_file(indexed.engine.index(), from, ToolSet::Explicit))
                .transpose()
                .map_err(|error| format!("from: {error}"))?;
            let searched = selected(indexed, p.languages.as_deref());
            let path_prefix = prefix_of(indexed, "path_prefix", p.path_prefix.as_deref())?;
            let line = p.line.map(NonZeroU32::get);
            let per_name: Vec<_> = p
                .names
                .iter()
                .map(|name| {
                    let written = Selector::new(name, path_prefix.as_deref()).with_line(line);
                    let Selected {
                        total,
                        shown,
                        others,
                        read_as,
                    } = selected_definitions(
                        &searched,
                        written.with_candidate_limit(CANDIDATES),
                        from.as_deref(),
                        limit,
                    );
                    (written, total, shown, others, read_as)
                })
                .collect();
            let wanted: Vec<_> = per_name
                .iter()
                .flat_map(|(_, _, found, _, _)| found.iter().map(|(_, found)| found.definition))
                .collect();
            let options = SourceOptions::default()
                .max_lines(SOURCE_LINES)
                .max_line_bytes(SOURCE_LINE_BYTES);
            let mut sources = indexed.engine.sources(&wanted, options).into_iter();
            let misses = Misses::of(indexed);
            let answers: Vec<NameDefinitions<'_>> = per_name
                .into_iter()
                .map(
                    |(selector, total, found, others, read_as)| NameDefinitions {
                        selector,
                        read_as,
                        total,
                        definitions: found
                            .into_iter()
                            .zip(&mut sources)
                            .map(|((family, found), source)| Read {
                                family,
                                definition: found.definition,
                                nearness: found.nearness,
                                source,
                            })
                            .collect(),
                        candidates: others
                            .into_iter()
                            .map(|(family, found)| (family, found.definition))
                            .collect(),
                        miss: if total == 0 {
                            misses.name(&searched, selector, |_| true)
                        } else {
                            NameMiss::default()
                        },
                    },
                )
                .collect();
            Ok(render::definitions(
                p.languages.as_deref().map(echo).as_deref(),
                indexed.languages.as_deref(),
                &answers,
            ))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "List the types that implement or extend a named interface, base class or trait, or the \
                       overrides of a method, transitively, nearest first, depth= marking one reached through others, \
                       at most 500 listed, fewer past 40,000 bytes; types_under lists those under a path. Use it when \
                       a contract changes, or to find a dynamic dispatch's real targets. A Go type that implements an \
                       interface by its methods alone is listed by=\"method_set\". The answer says what it cannot \
                       list: a type that holds a Go method through an embedded field, implements a TypeScript \
                       interface or a Python Protocol without naming it, or takes a Rust trait from a blanket impl or \
                       is outside the graph, naming the impl. A name no indexed type or method has, as a library's \
                       io.Reader, lists under outside_graph=true the types whose written parents end with it, one \
                       hop. A name several types end with lists them instead."
    )]
    async fn find_implementations(
        &self,
        Parameters(p): Parameters<FindImplementationsParams>,
    ) -> Result<String, String> {
        named("name", &p.name)?;
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let searched = selected(indexed, p.languages.as_deref());
            let path_prefix = prefix_of(indexed, "path_prefix", p.path_prefix.as_deref())?;
            let types_under = prefix_of(indexed, "types_under", p.types_under.as_deref())?;
            let types_under = types_under.as_deref();
            let written = Selector::new(&p.name, path_prefix.as_deref())
                .with_line(p.line.map(NonZeroU32::get))
                .with_candidate_limit(CANDIDATES);
            let limit = types_under.map_or(IMPLEMENTORS, |_| usize::MAX);
            let (mut found, [read_as]) = ask_reading(
                searched.iter().copied(),
                [written],
                is_parent,
                |(family, graph), [named]| {
                    Some((family, graph.implementations(named, u32::MAX, limit)?))
                },
            );
            let mut room = IMPLEMENTORS;
            let mut excluded = 0;
            for (_, implementations) in &mut found {
                excluded += kept_under(
                    &mut implementations.found,
                    |implementor| implementor.symbol.file,
                    types_under,
                    room,
                );
                room -= implementations.found.len();
            }
            let named = written.with_name(read_as.as_deref().unwrap_or(&p.name));
            let languages = p.languages.as_deref().map(echo);
            let ask = CallersAsk {
                selector: written,
                read_as: read_as.as_deref(),
                languages: languages.as_deref(),
                role: None,
                built: indexed.languages.as_deref(),
            };
            let listed = TypesUnder {
                under: types_under,
                excluded,
            };
            if !found.is_empty() {
                return Ok(render::implementations(
                    &ask,
                    listed,
                    &found,
                    &NameMiss::default(),
                ));
            }
            if let Some(answer) = overrides(&searched, &ask, types_under) {
                return Ok(answer);
            }
            let instead =
                kartta::unmatched(searched.iter().copied(), named, is_parent, SUGGESTIONS);
            let (outside, excluded) =
                outside_graph(&searched, written, instead.as_ref(), types_under);
            if !outside.is_empty() {
                let listed = TypesUnder { excluded, ..listed };
                return Ok(render::implementations_outside(&ask, listed, &outside));
            }
            let unmatched = instead.map_or_else(
                || {
                    Unmatched::Suggested(suggestions(
                        searched.iter().copied(),
                        named.name,
                        SUGGESTIONS,
                    ))
                },
                Unmatched::Named,
            );
            let miss = NameMiss {
                unmatched,
                unrecorded_definitions: Misses::of(indexed)
                    .unrecorded_definitions(&searched, named),
            };
            Ok(render::implementations(&ask, listed, &found, &miss))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Find every file that imports or includes a given file, directly or through a chain of imports \
                       up to hops: the downstream files of a shared module, header or type-definition file. This is \
                       whole-file impact: for lines use impact_of_edit, for one function find_callers. It answers \
                       <file/> records nearest first. A Go file counts every importer of its package, and a Rust file \
                       the mod declarations that load it, not the files that use its items: the answer's note says \
                       what the file's language counts. A C++, DSHL, JS/TS or Jam file of another language whose \
                       include, import or Sources names the file is listed first, marked with its lang=."
    )]
    async fn find_importers(
        &self,
        Parameters(p): Parameters<FindImportersParams>,
    ) -> Result<String, String> {
        self.answer(&p.root, move |indexed| {
            let file = &*held_file(indexed.engine.index(), &p.file, ToolSet::Explicit)?;
            let claimed = indexed.engine.graph_of(file);
            let hops = p.hops.map_or(IMPORTER_HOPS, NonZeroU32::get);
            let dependents = claimed.and_then(|(_, graph)| graph.dependents(file, hops, 0));
            let counted =
                claimed.and_then(|(family, graph)| Some((family, graph.conventions().includers?)));
            let graphless = Graphless::of(&indexed.engine, file, claimed.map(|(family, _)| family));
            let elsewhere: Vec<Elsewhere<'_>> = (indexed.engine.graphs())
                .filter(|&(family, _)| claimed.is_none_or(|(own, _)| own != family))
                .filter_map(|(family, graph)| {
                    let counted = graph.conventions().foreign_includers?;
                    let files = graph.direct_includers(file);
                    (!files.is_empty()).then_some(Elsewhere {
                        family,
                        counted,
                        files,
                    })
                })
                .collect();
            let ask = ImportersAsk {
                file,
                listed: p.limit.map_or(IMPORTERS_LISTED, NonZeroUsize::get),
                elsewhere: &elsewhere,
            };
            Ok(render::importers(
                &ask,
                graphless,
                dependents.as_ref(),
                counted,
            ))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "List the definitions of one known file in source order: \"where in this file is X?\" when the \
                       file is known and the place is not. Each <symbol/> carries its kind, lines= span, sig, owner, \
                       and in= the qn of the listed definition holding it. Read the one span you need instead of the \
                       whole file or a guessed window. A file no code graph holds and a file with no recorded \
                       definition both answer total=\"0\", told apart by the note. The limit goes to the \
                       definitions outside the labels, the bodies a macro call or a test registration heads, before \
                       the labels, and what it keeps stays in source order; a cut outline counts the labels with the \
                       definitions they hold in labels=, and the listed ones in labels_shown=. For the callers and \
                       reach of a range, use impact_of_edit."
    )]
    async fn file_outline(
        &self,
        Parameters(p): Parameters<FileOutlineParams>,
    ) -> Result<String, String> {
        self.answer(&p.root, move |indexed| {
            let file = &*held_file(indexed.engine.index(), &p.file, ToolSet::Explicit)?;
            let claimed = indexed.engine.graph_of(file);
            let held = claimed
                .and_then(|(family, graph)| {
                    let unrecorded = UnrecordedDefinitions::of(family, graph);
                    Some((graph.outline(file)?, unrecorded))
                })
                .ok_or_else(|| {
                    let family = claimed.map(|(family, _)| family);
                    Graphless::of(&indexed.engine, file, family).note()
                })
                .and_then(|(definitions, unrecorded)| {
                    let definitions = read_outline(&indexed.engine, file, definitions)?;
                    Ok((definitions, unrecorded))
                });
            let listed = p.limit.map_or(OUTLINE_LISTED, NonZeroUsize::get);
            Ok(render::outline(file, held, listed))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Find the shortest chain of calls from one symbol to another: \"does this entry point reach that \
                       function, and how?\" in one call, where following calls by hand takes a read per hop. It \
                       answers per language a <match> with one <ref/> per caller in call order, the last one calling \
                       to, and hops=0 when from and to are one symbol. A match without a chain carries found=false and \
                       a note: no chain within hops, or the node cap stopped the search, and neither shows that the \
                       code holds none; at_hops_bound= counts the callers a longer chain could pass through. A miss \
                       the cap did not stop counts in callers= what reaches to and in callees= what from reaches \
                       within hops, as find_callees walks it, and lists the first 50 calls the graph could not follow \
                       as <unresolved/> records, each with a miss= as find_callees writes it or a through= naming an \
                       interface method no method of the graph implements. Only the picked pair is searched: \
                       passed_over_from= and passed_over_to= count the other symbols each name selects."
    )]
    async fn find_call_path(
        &self,
        Parameters(p): Parameters<FindCallPathParams>,
    ) -> Result<String, String> {
        named("from", &p.from)?;
        named("to", &p.to)?;
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let hops = p.hops.map_or(PATH_HOPS, NonZeroU32::get);
            let floor = p.min_confidence.unwrap_or_default().floor();
            let limits = Limits::new(hops)
                .with_min_confidence(floor)
                .with_max_symbols(PATH_MAX_SYMBOLS)
                .with_unbound(CALLEES_UNRESOLVED);
            let searched = selected(indexed, p.languages.as_deref());
            let from_path_prefix =
                prefix_of(indexed, "from_path_prefix", p.from_path_prefix.as_deref())?;
            let to_path_prefix = prefix_of(indexed, "to_path_prefix", p.to_path_prefix.as_deref())?;
            let written = [
                Selector::new(&p.from, from_path_prefix.as_deref())
                    .with_line(p.from_line.map(NonZeroU32::get))
                    .with_candidate_limit(CANDIDATES),
                Selector::new(&p.to, to_path_prefix.as_deref())
                    .with_line(p.to_line.map(NonZeroU32::get))
                    .with_candidate_limit(CANDIDATES),
            ];
            let (paths, [from_read_as, to_read_as]) = ask_reading(
                searched.iter().copied(),
                written,
                |_| true,
                |(family, graph), [from, to]| Some((family, graph.call_path(from, to, limits)?)),
            );
            let from = written[0].with_name(from_read_as.as_deref().unwrap_or(&p.from));
            let to = written[1].with_name(to_read_as.as_deref().unwrap_or(&p.to));
            let misses = Misses::of(indexed);
            let missed_ends: Vec<_> = if paths.is_empty() {
                [("from", from), ("to", to)]
                    .into_iter()
                    .filter(|&(_, end)| !selects_as_callers(searched.iter().copied(), end))
                    .map(|(name, end)| (name, end, misses.name(&searched, end, |_| true)))
                    .collect()
            } else {
                Vec::new()
            };
            let selected_in: [Vec<&str>; 2] = if paths.is_empty() && missed_ends.is_empty() {
                [from, to].map(|end| {
                    searched
                        .iter()
                        .filter(|&&pair| selects_as_callers(iter::once(pair), end))
                        .map(|&(family, _)| family)
                        .collect()
                })
            } else {
                Default::default()
            };
            let languages = p.languages.as_deref().map(echo);
            let ask = PathAsk {
                from: &p.from,
                from_read_as: from_read_as.as_deref(),
                to: &p.to,
                to_read_as: to_read_as.as_deref(),
                languages: languages.as_deref(),
                hops,
                built: indexed.languages.as_deref(),
            };
            Ok(render::call_path(&ask, &paths, &selected_in, &missed_ends))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "List every site where a symbol is used: its calls, its uses as a type, and each read and write \
                       of a field, a constant or a variable. Answers \"where is this type, field, constant or function \
                       used?\" and \"who sets Config.Timeout?\" (access=\"write\") without a text search that also \
                       matches strings, comments and namesakes. It answers per language a <match> whose sites come in \
                       <file> records, most sites first, one <ref/> per enclosing symbol, site kind and in_closure= \
                       with site= call, type, read, write or update. A match lists 100 sites and names 50 more \
                       files by count; sites_under lists those under a path. file_scope= counts the files whose top \
                       level names the symbol, at= its first line. A match names its language where that language \
                       records none of its symbol's uses, and a <candidate/> names them in unrecorded=; no language \
                       records the reads of a body's local values, the uses of its local types, or its local \
                       functions taken as values, and a call through a value resolves only where the graph can name \
                       its type, so a missing site does not show an unused symbol. A name several symbols end with \
                       lists them instead."
    )]
    async fn find_references(
        &self,
        Parameters(p): Parameters<FindReferencesParams>,
    ) -> Result<String, String> {
        named("name", &p.name)?;
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let floor = p.min_confidence.unwrap_or_default().floor();
            let searched = selected(indexed, p.languages.as_deref());
            let path_prefix = prefix_of(indexed, "path_prefix", p.path_prefix.as_deref())?;
            let sites_under = prefix_of(indexed, "sites_under", p.sites_under.as_deref())?;
            let written = Selector::new(&p.name, path_prefix.as_deref())
                .with_line(p.line.map(NonZeroU32::get))
                .with_candidate_limit(CANDIDATES);
            let (found, [read_as]) = ask_reading(
                searched.iter().copied(),
                [written],
                is_referent,
                |(family, graph), [named]| {
                    let query = SiteQuery::new(usize::MAX).with_min_confidence(floor);
                    let query = p
                        .access
                        .map_or(query, |access| query.with_access(access.access()));
                    Some((family, graph.conventions(), graph.references(named, query)?))
                },
            );
            let named = written.with_name(read_as.as_deref().unwrap_or(&p.name));
            let miss = if found.is_empty() {
                Misses::of(indexed).name(&searched, named, is_referent)
            } else {
                NameMiss::default()
            };
            let languages = p.languages.as_deref().map(echo);
            let ask = CallersAsk {
                selector: written,
                read_as: read_as.as_deref(),
                languages: languages.as_deref(),
                role: None,
                built: indexed.languages.as_deref(),
            };
            let listed = SiteFilter {
                one_access: p.access.is_some(),
                under: sites_under.as_deref(),
            };
            Ok(render::references(&ask, listed, &found, &miss))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Assess what editing a span of one file reaches: \"what breaks if I touch these lines?\" for a \
                       hunk under review or an edit you plan. For one named function use find_callers, for a whole \
                       file find_importers, for a diff of several hunks impact_of_change. It answers one <symbol> per \
                       definition overlapping the span, widest reach first, each with its direct callers and callees, \
                       or a field's or value's users, and reach= the symbols that depend on it within 3 hops, graded \
                       in reach_band low to critical unless it leaves out type or top level uses. The file's includes \
                       and includers follow. Top level code that uses a caller goes unreported. A span of top level \
                       code alone answers no symbol, which does not make the edit safe."
    )]
    async fn impact_of_edit(
        &self,
        Parameters(p): Parameters<ImpactOfEditParams>,
    ) -> Result<String, String> {
        let start_line = p.start_line.get();
        let end_line = p.end_line.map_or(u32::MAX, NonZeroU32::get);
        if end_line < start_line {
            return Err(format!(
                "end_line {end_line} is before start_line {start_line}"
            ));
        }
        self.answer(&p.root, move |indexed| {
            let limits = Limits::new(IMPACT_DEPTH).with_max_symbols(IMPACT_MAX_SYMBOLS);
            let query = SegmentQuery::new(limits).with_call_limit(IMPACT_CALLS);
            let file = &*held_file(indexed.engine.index(), &p.file, ToolSet::Explicit)?;
            let claimed = indexed.engine.graph_of(file);
            let segment = claimed
                .and_then(|(_, graph)| graph.analyze_segment(file, start_line..=end_line, query));
            let recorded = claimed.map(|(family, graph)| (family, graph.conventions()));
            let graphless = Graphless::of(&indexed.engine, file, claimed.map(|(family, _)| family));
            let ask = EditAsk {
                file,
                lines: (start_line, end_line),
                listed: p.limit.map_or(IMPACT_LISTED, NonZeroUsize::get),
            };
            Ok(render::impact(
                &ask,
                graphless,
                recorded.zip(segment.as_ref()),
            ))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Assess what a whole change reaches - a diff under review or a planned edit across files and \
                       languages: the symbols it touches, how far each spreads through its callers, or a field's or \
                       value's users, and where those spreads meet. For one span with its callees and includes, \
                       use impact_of_edit. Pass regions, a diff, or both. It answers the footprint, every \
                       symbol the changed symbols' callers reach within 3 hops; <seeds>, the changed symbols widest \
                       reach first, each with its direct callers and its reach_band low to critical unless it leaves \
                       out type or top level uses; and <hotspots>, the symbols two or more of them reach. A change \
                       that overlaps no symbol answers changed_symbols=0, regions in files no graph holds are counted \
                       by why, and diff hunks whose lines the tree does not hold, which name no symbol, in \
                       unmatched_hunks. Callers through dynamic dispatch, function values and code outside the \
                       repository are not seen, nor is top level code that uses a caller, so a small footprint does \
                       not prove it safe."
    )]
    async fn impact_of_change(
        &self,
        Parameters(p): Parameters<ImpactOfChangeParams>,
    ) -> Result<String, String> {
        let limit = p.limit.map_or(CHANGE_LISTED, NonZeroUsize::get);
        let regions = p.regions.unwrap_or_default();
        let named = regions.len();
        let mut changed = changed_regions(regions, p.diff.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let total = changed.len();
            let (regions, hunks) = changed.split_at_mut(named);
            for (at, region) in regions.iter().enumerate() {
                held_file(indexed.engine.index(), &region.path, ToolSet::Explicit)
                    .map_err(|error| format!("regions[{at}]: {error}"))?;
            }
            let mut matched: Vec<&Changed> = regions.iter().collect();
            let unmatched = diff::match_hunks(&indexed.engine, hunks, &mut matched);
            let regions: Vec<Region<'_>> = matched
                .iter()
                .map(|changed| Region::new(&changed.path, changed.lines.clone()))
                .collect();
            let limits = Limits::new(IMPACT_DEPTH).with_max_symbols(IMPACT_MAX_SYMBOLS);
            let query = ChangeQuery::new(limits)
                .with_consumer_limit(CHANGE_CONSUMERS)
                .with_seed_limit(limit)
                .with_hotspot_limit(limit);
            let change = indexed.engine.analyze_change(&regions, query);
            let unbuilt = Unbuilt::of(&indexed.engine, &regions, &change);
            Ok(render::change(
                (total, &unmatched),
                (&indexed.engine, &change),
                &unbuilt,
                limit,
            ))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Find definitions nothing in the repository calls or uses - clean-up candidates, as in \
                       \"which functions of this crate or directory does nothing call?\". It judges functions, methods \
                       and macros by calls, and Go types, fields, variables and constants by uses. Scope it with \
                       path_prefix, the crate's or the directory's path, and call it with no lookup before it: a \
                       path_prefix the index does not hold answers the nearest paths it holds. Unscoped, a large tree \
                       takes seconds. It answers a <symbol/> per \
                       definition in path order, exported=true on one its language exports as public API, and counts \
                       in <unjudged/> what it did not judge and why. A listing is a candidate, not a proof: calls \
                       through function values or callbacks, callers outside the repository (services, scripts, a \
                       runtime calling by name) and dynamic dispatch are unseen - grep the name and check how it is \
                       registered before deleting it."
    )]
    async fn find_unused(
        &self,
        Parameters(p): Parameters<FindUnusedParams>,
    ) -> Result<String, String> {
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let limit = p.limit.map_or(UNUSED, NonZeroUsize::get);
            let path_prefix = prefix_of(indexed, "path_prefix", p.path_prefix.as_deref())?;
            let judged: Vec<_> = selected(indexed, p.languages.as_deref())
                .into_iter()
                .map(|(family, graph)| {
                    (family, graph.dead_code(&[], path_prefix.as_deref(), limit))
                })
                .collect();
            let languages = p.languages.as_deref().map(echo);
            let ask = UnusedAsk {
                languages: languages.as_deref(),
                path_prefix: path_prefix.as_deref(),
                limit,
            };
            Ok(render::unused(&ask, &judged))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Trace who calls a function or method, hop by hop back from it: \"what is affected if I change \
                       this function?\" For a field's or a variable's reads and writes use find_references. It answers \
                       per language a <match> with its callers as <ref/> records nearest first, consumer and entry \
                       code ahead of test and generated code within a hop, and counts them by role. file_scope= counts \
                       the files whose top level calls or uses the symbol, at hops 1, or a caller the walk followed, \
                       at one hop past it, each once, at= its first line, after the callers, nearest first, unless \
                       role is set. A match with no callers says why: entry point, dead code, or dynamic dispatch for \
                       a callable, or the uses of it as a value that find_references lists, or that its graph \
                       records no such use; find_references for a field, grep for an enum variant. \
                       Calls through an interface may be missed - check find_implementations of the interface too."
    )]
    async fn find_callers(
        &self,
        Parameters(p): Parameters<FindCallersParams>,
    ) -> Result<String, String> {
        named("name", &p.name)?;
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let limits = Limits::new(p.hops.map_or(CALLER_HOPS, NonZeroU32::get))
                .with_min_confidence(p.min_confidence.unwrap_or_default().floor())
                .with_max_symbols(CALLERS_MAX_SYMBOLS)
                .with_ambiguous(AMBIGUOUS_LISTED);
            let searched = selected(indexed, p.languages.as_deref());
            let path_prefix = prefix_of(indexed, "path_prefix", p.path_prefix.as_deref())?;
            let written = Selector::new(&p.name, path_prefix.as_deref())
                .with_line(p.line.map(NonZeroU32::get))
                .with_candidate_limit(CANDIDATES);
            let (walks, [read_as]) = ask_reading(
                searched.iter().copied(),
                [written],
                |_| true,
                |(family, graph), [named]| Some((family, graph.callers(named, limits)?)),
            );
            let named = written.with_name(read_as.as_deref().unwrap_or(&p.name));
            let miss = if walks.is_empty() {
                Misses::of(indexed).name(&searched, named, |_| true)
            } else {
                NameMiss::default()
            };
            let languages = p.languages.as_deref().map(echo);
            let ask = CallersAsk {
                selector: written,
                read_as: read_as.as_deref(),
                languages: languages.as_deref(),
                role: p.role.map(CallerRole::as_str),
                built: indexed.languages.as_deref(),
            };
            let listed = p.limit.map_or(CALLERS_LISTED, NonZeroUsize::get);
            Ok(render::callers(&ask, &walks, &miss, listed))
        })
        .await
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Trace what a function or method calls - the forward half of find_callers: \"what does X depend \
                       on, what runs when it runs?\" without reading each body. It answers per language a <match> with \
                       its callees as <ref/>, nearest first. unresolved= counts calls in bodies walked that bound no \
                       definition the graph holds. A call that reaches a method through a type outside the graph is \
                       none of them. The first 50 follow as <unresolved/> records with the callee as written, \
                       receiver=, the receiver as the graph spells it, often its type (T for Go's t.M() on a t T), \
                       empty when unknown, and a miss=: external_import, a package outside the tree; not_exported; \
                       undefined, a builtin or outside code; not_admitted, a definition the call cannot bind; \
                       ambiguous; or past_bound. A call bound to an interface, trait or base-class method goes on to \
                       the methods of its name that implement it, only those of the class its receiver is typed as and \
                       below where that is a subclass, each with through= that method, unless the call names the \
                       member that runs, as parent::f() and Base::f() do. A call through a function value binds only \
                       where the graph names its target, so one missing here can still run."
    )]
    async fn find_callees(
        &self,
        Parameters(p): Parameters<FindCalleesParams>,
    ) -> Result<String, String> {
        named("name", &p.name)?;
        CATALOG.check(p.languages.as_deref())?;
        self.answer(&p.root, move |indexed| {
            let limits = Limits::new(p.hops.map_or(CALLEE_HOPS, NonZeroU32::get))
                .with_min_confidence(p.min_confidence.unwrap_or_default().floor())
                .with_max_symbols(CALLERS_MAX_SYMBOLS)
                .with_unbound(CALLEES_UNRESOLVED);
            let searched = selected(indexed, p.languages.as_deref());
            let path_prefix = prefix_of(indexed, "path_prefix", p.path_prefix.as_deref())?;
            let written = Selector::new(&p.name, path_prefix.as_deref())
                .with_line(p.line.map(NonZeroU32::get))
                .with_candidate_limit(CANDIDATES);
            let (walks, [read_as]) = ask_reading(
                searched.iter().copied(),
                [written],
                |_| true,
                |(family, graph), [named]| graph.callees(named, limits).map(|walk| (family, walk)),
            );
            let named = written.with_name(read_as.as_deref().unwrap_or(&p.name));
            let miss = if walks.is_empty() {
                Misses::of(indexed).name(&searched, named, |_| true)
            } else {
                NameMiss::default()
            };
            let languages = p.languages.as_deref().map(echo);
            let ask = CallersAsk {
                selector: written,
                read_as: read_as.as_deref(),
                languages: languages.as_deref(),
                role: None,
                built: indexed.languages.as_deref(),
            };
            Ok(render::callees(&ask, &walks, &miss))
        })
        .await
    }
}

/// The instructions the explicit set's `initialize` answer carries.
const INSTRUCTIONS: &str = "kartta answers structural questions about a code repository: \
    where symbols are defined, who calls \
    them and what they call, where they are used, what implements an interface, which files import a file, \
    and what an edit would break. The server holds an index of each repository root it built, and every \
    tool names the absolute root it asks about: a root the server holds no index of is a tool error that \
    names the roots it holds. index_stats without a root shows each root held, built, building or failed. \
    Call index_root with the repository's absolute root when index_stats shows no index of it. An \
    index_root whose build runs past 30 s answers status=\"building\": call index_stats until it answers \
    the index. Each language has its own code \
    graph, and no tool follows a link between languages, such as a call through FFI, but \
    find_importers lists the C++, DSHL, JS/TS and Jam files whose include, import or Sources names a \
    file of another language. A path or \
    a path_prefix the index does not hold is a tool error naming what is wrong with it and the nearest \
    paths held. Every answer counts in one vocabulary: total= is every record an element counted, \
    shown= how many it lists where it lists fewer, truncated=\"true\" marks a list or a body that is \
    incomplete, and hops= a distance along calls or imports. \
    loc= is file:start-end, a definition's span, or file:line for one line, and lines= is that span without \
    the file, on a record inside a <file> or an answer of one file. role= marks a reach artifact as test, \
    entry or generated, and an ordinary caller, callee or site as \"consumer\". confidence=\"likely\" (bound \
    through the module layout, to a definition a macro writes, to the first of the overloads its argument \
    count leaves, or by the name alone to its one callable in the tree or in the caller's directory) or \
    \"guess\" (bound by the name alone otherwise) marks a call or use that binds weakly, maybe another \
    symbol, and an unmarked one is certain. A name no definition carries answers up to 5 close alternatives (did \
    you mean): those named one edit from it, which one_edit= counts, or else the best search hits. \
    at= is the line of a call or use, in the calling or using file. through= names the \
    interface, trait or base-class member a call binds through (through_outside= a type outside the graph), so \
    another implementation may run, or the Go field it calls. in_closure= marks a site in a closure. \
    passed_over= counts the other symbols a name selects, the first 5 listed as <candidate/> records: pass \
    one's file as path_prefix and its line as line, or find_call_path's from_ and to_ forms, to pick it. These \
    counts appear when not zero: unexpanded= the records at the hops limit whose own \
    callers, callees or importers were not followed, turned_away= what a node cap turned away, \
    below_confidence= what min_confidence dropped, ambiguous= the calls or uses of the name that bound no \
    definition and may mean the symbol, the first 20 listed as <ambiguous/> records in find_callers and \
    find_references, those in files that see the symbol first, excluded= what a filter of the call (excludes, \
    skip_dotfiles, sites_under) left out, and unresolved= calls that bound no definition the graph holds. \
    Intent map: a file by name -> find_files; files matching a glob -> glob_files; list one \
    directory -> list_dir; lines matching a regex / quote exact code -> grep; where is X \
    defined -> find_symbols; files a task in words touches -> task_files; is there code for a need \
    already -> find_existing; where in a known file is X -> file_outline; read the source of X -> \
    read_definitions; who calls X / what breaks if I change it -> find_callers; what does X call -> \
    find_callees; where is X used -> find_references; does X reach Y through calls -> find_call_path; what \
    implements X -> find_implementations; what code does nothing call -> find_unused; which files import \
    this file -> find_importers; how risky is a hunk or edit -> impact_of_edit; what does a whole \
    diff reach -> impact_of_change; what languages and how much code -> index_stats; files \
    changed while index_stats shows watch off -> refresh.";

#[tool_handler(router = self.tool_router)]
#[expect(
    clippy::unused_async_trait_impl,
    reason = "the SDK's tool_handler macro writes the handler's async methods"
)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let instructions = match self.config.tools {
            ToolSet::Explicit => INSTRUCTIONS,
            ToolSet::Compact => compact::INSTRUCTIONS,
        };
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(instructions);
        info.server_info = Implementation::new("kartta-mcp", env!("CARGO_PKG_VERSION"));
        info
    }
}

/// The regions of an `impact_of_change` call: `regions` in order, then the hunks of `diff`.
fn changed_regions(
    regions: Vec<crate::params::ChangedRegion>,
    diff: Option<&str>,
) -> Result<Vec<Changed>, String> {
    let mut changed = Vec::with_capacity(regions.len());
    for (at, region) in regions.into_iter().enumerate() {
        let start = region.start_line.map_or(1, NonZeroU32::get);
        let end = region.end_line.map_or(u32::MAX, NonZeroU32::get);
        if end < start {
            return Err(format!(
                "regions[{at}]: end_line {end} is before start_line {start}"
            ));
        }
        let mut path = region.file;
        match relative(&path) {
            Cow::Borrowed(read) => {
                let dropped = path.len() - read.len();
                path.drain(..dropped);
            }
            Cow::Owned(read) => path = read,
        }
        changed.push(Changed {
            path,
            lines: start..=end,
            text: String::new(),
        });
    }
    if let Some(diff) = diff {
        let regions = changed.len();
        diff::regions(diff, &mut changed)?;
        if changed.len() == regions {
            return Err(
                "diff holds no hunk under a +++ file header - pass git diff output unedited, hunk bodies included"
                    .to_owned(),
            );
        }
    }
    if changed.is_empty() {
        return Err("pass at least one region, or a diff".to_owned());
    }
    Ok(changed)
}

/// The path prefix a call names in its parameter `parameter`, read as [`relative`] reads it and checked as
/// [`held_prefix`] checks it, or `None` when it names none.
fn prefix_of<'p>(
    indexed: &Indexed,
    parameter: &str,
    prefix: Option<&'p str>,
) -> Result<Option<Cow<'p, str>>, String> {
    let Some(prefix) = prefix.map(relative) else {
        return Ok(None);
    };
    held_prefix(indexed.engine.index(), &prefix, ToolSet::Explicit)
        .map_err(|error| format!("{parameter}: {error}"))?;
    Ok(Some(prefix))
}

/// The globs that match the `list_dir` excludes `names` literally at any depth, or the tool error for the first name
/// that holds a glob character or a `\` and names no directory the index holds: such a name reads as a glob or as a
/// Windows path, and an exclude that excludes nothing says nothing.
fn collapsed(index: &Index, names: &[String]) -> Result<Vec<String>, String> {
    let marked = names
        .iter()
        .filter_map(|name| {
            name.chars()
                .find(|&character| escaped(character))
                .map(|character| (name.as_str(), character))
        })
        .collect();
    if let Some((name, character)) = unheld_dir(index, marked) {
        let fault = if character == '\\' {
            "holds a \\".to_owned()
        } else {
            format!("holds the glob character {character}")
        };
        return Err(format!(
            "excludes: {name:?} {fault} and names no indexed directory - list_dir excludes are directory names, \
             matched literally at any depth, such as \"vendor\" or \"pkg/deep\""
        ));
    }
    Ok(names.iter().map(|name| literal(name)).collect())
}

/// Whether the query glob dialect reads `character` as other than itself.
fn escaped(character: char) -> bool {
    character == '\\' || GLOB_CHARACTERS.contains(&character)
}

/// The glob that matches `name` literally at any depth, each character the dialect reads otherwise escaped.
fn literal(name: &str) -> String {
    let mut glob = String::from("**/");
    for character in name.chars() {
        if escaped(character) {
            glob.push('\\');
        }
        glob.push(character);
    }
    glob
}

/// The first of `names` that no directory the index holds bears, its path being the name or ending in a `/` and the
/// name, with the character it was paired with: at most one pass over the index's paths for all of them.
fn unheld_dir<'n>(index: &Index, mut names: Vec<(&'n str, char)>) -> Option<(&'n str, char)> {
    let mut paths = index.paths();
    for at in 0..index.len() {
        if names.is_empty() {
            return None;
        }
        if index.kind_at(at) == EntryKind::Dir {
            let path = paths.get(at);
            names.retain(|&(name, _)| {
                !path
                    .strip_suffix(name)
                    .is_some_and(|above| above.is_empty() || above.ends_with('/'))
            });
        }
    }
    names.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_name_matches_only_itself_at_any_depth() {
        let filter = Filter::new([literal("a!,c")]).unwrap();

        assert!(filter.matches("x/y/a!,c"));
        assert!(!filter.matches("x/a,c"));
    }

    #[test]
    fn a_literal_name_matches_each_glob_character_as_itself() {
        for name in ["de*p", "de?p", "de[e]p", "dee]p", "{deep}", "dee}p"] {
            let filter = Filter::new([literal(name)]).unwrap();

            assert!(filter.matches(&format!("x/{name}")), "{name}");
            assert!(!filter.matches("x/deep"), "{name}");
        }
    }

    /// Windows cannot spell a name that holds a `\`, so the case exists only where a filename may hold one.
    #[cfg(unix)]
    #[test]
    fn a_literal_name_matches_the_backslash_a_unix_name_holds() {
        let filter = Filter::new([literal(r"a\b")]).unwrap();

        assert!(filter.matches(r"x/y/a\b"));
        assert!(!filter.matches("x/ab"));
    }

    async fn until_cancelled(cancel: CancelToken) -> &'static str {
        for _ in 0..1000 {
            if cancel.is_cancelled() {
                return "stopped early";
            }
            tokio::task::yield_now().await;
        }
        "never cancelled"
    }

    /// Returns once `roots` holds an index of `root` to answer from.
    async fn indexed(roots: &Roots, root: &str) {
        while roots.current(root).is_err() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Returns once `roots` builds `request`.
    async fn building(roots: &Roots, request: &Request) {
        while roots.building(request).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn an_index_root_whose_build_outlasts_the_wait_answers_building_and_the_build_runs_on() {
        let first = tempfile::tempdir().unwrap();
        std::fs::write(first.path().join("a.go"), "package a\n\nfunc A() {}\n").unwrap();
        let second = tempfile::tempdir().unwrap();
        let mut server = Server::with_config(Config {
            watch: false,
            max_roots: NonZeroUsize::MIN,
            ..Config::default()
        });
        server.index_wait = Duration::from_millis(50);
        assert_eq!(server.index_at_launch(first.path().to_owned()).await, None);
        let held = server
            .roots
            .current(&first.path().display().to_string())
            .unwrap();
        let root = second.path().display().to_string();
        let params = IndexRootParams {
            root: root.clone(),
            languages: None,
            index_ignored: None,
        };

        let answer = tokio::time::timeout(
            Duration::from_secs(10),
            server.index_root(Parameters(params)),
        )
        .await
        .expect("index_root held the request for the whole build")
        .unwrap();
        drop(held);

        assert!(
            answer.starts_with("<index root=") && answer.contains(" status=\"building\" "),
            "{answer}"
        );
        let launched = first.path().display().to_string();
        assert!(
            answer.ends_with(&format!(
                "\nthis index_root dropped {launched:?} to stay within KARTTA_MAX_ROOTS=1 roots, the root a call \
                 named least recently - call index_root with root {launched:?} to build it again"
            )),
            "{answer}"
        );
        let ran_on =
            tokio::time::timeout(Duration::from_secs(10), indexed(&server.roots, &root)).await;
        assert!(ran_on.is_ok(), "the build stopped short of its index");
        assert_eq!(
            server.roots.current(&root).unwrap().read().unwrap().root,
            root
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_index_root_of_another_spelling_of_a_building_root_answers_that_build() {
        let (first, second, links) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let link = links.path().join("link");
        std::os::unix::fs::symlink(second.path(), &link).unwrap();
        let mut server = Server::with_config(Config {
            watch: false,
            max_roots: NonZeroUsize::MIN,
            ..Config::default()
        });
        server.index_wait = Duration::from_millis(50);
        assert_eq!(server.index_at_launch(first.path().to_owned()).await, None);
        let held = server
            .roots
            .current(&first.path().display().to_string())
            .unwrap();
        let params = |root: &std::path::Path| IndexRootParams {
            root: root.display().to_string(),
            languages: None,
            index_ignored: None,
        };
        drop(server.index_root(Parameters(params(second.path()))).await);

        let answer = tokio::time::timeout(
            Duration::from_secs(10),
            server.index_root(Parameters(params(&link))),
        )
        .await
        .expect("index_root held the request for the whole build")
        .unwrap();
        drop(held);

        let root = second.path().display().to_string();
        assert!(
            answer.starts_with(&format!("<index root={root:?}"))
                && answer.contains(" status=\"building\" "),
            "{answer}"
        );
    }

    #[tokio::test]
    async fn an_index_root_whose_build_is_replaced_names_the_root_it_dropped_beside_the_error() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let server = Server::with_config(Config {
            watch: false,
            max_roots: NonZeroUsize::MIN,
            ..Config::default()
        });
        assert_eq!(server.index_at_launch(first.path().to_owned()).await, None);
        let held = server
            .roots
            .current(&first.path().display().to_string())
            .unwrap();
        let go = vec!["go".to_owned()];
        let params = |languages: Option<&[String]>| IndexRootParams {
            root: second.path().display().to_string(),
            languages: languages.map(<[String]>::to_vec),
            index_ignored: None,
        };
        let request = |languages: Option<&[String]>| Request {
            root: second.path().to_owned(),
            languages: CATALOG.to_build(languages),
            index_ignored: false,
        };

        let (replaced, replacing, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                server.index_root(Parameters(params(None))),
                async {
                    building(&server.roots, &request(None)).await;
                    server.index_root(Parameters(params(Some(&go)))).await
                },
                async {
                    building(&server.roots, &request(Some(&go))).await;
                    drop(held);
                }
            )
        })
        .await
        .expect("an index_root never answered");

        let launched = first.path().display().to_string();
        assert_eq!(
            replaced,
            Err(format!(
                "a later index_root replaced this build before it finished\nthis index_root dropped {launched:?} to \
                 stay within KARTTA_MAX_ROOTS=1 roots, the root a call named least recently - call index_root with \
                 root {launched:?} to build it again"
            ))
        );
        assert!(
            replacing
                .as_ref()
                .is_ok_and(|answer| !answer.contains("dropped")),
            "the replacing call dropped no root: {replacing:?}"
        );
    }

    #[tokio::test]
    async fn a_listing_names_a_root_that_cannot_answer_beside_the_roots_that_do() {
        let trees = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let server = Server::with_config(Config {
            watch: false,
            ..Config::default()
        });
        let [first, second] = trees
            .each_ref()
            .map(|tree| tree.path().display().to_string());
        for (tree, root) in trees.iter().zip([&first, &second]) {
            std::fs::write(tree.path().join("a.go"), "package a\n\nfunc A() {}\n").unwrap();
            let params = IndexRootParams {
                root: root.clone(),
                languages: None,
                index_ignored: None,
            };
            server.index_root(Parameters(params)).await.unwrap();
        }
        server.roots.current(&first).unwrap().poison();
        let params = IndexStatsParams {
            root: None,
            coverage: None,
        };

        let listing = server.index_stats(Parameters(params)).await.unwrap();

        let broken = format!(
            "<roots total=\"2\">\n<index root={first:?} status=\"broken\">a refresh of {first} panicked"
        );
        assert!(listing.starts_with(&broken), "{listing}");
        assert!(
            listing.contains(&format!("\n<index root={second:?} files=\"1\" ")),
            "{listing}"
        );
    }

    #[tokio::test]
    async fn a_stop_cancels_the_answering_work_and_its_answer_still_arrives() {
        let answered = stop_on(std::future::ready(()), until_cancelled).await;

        assert_eq!(answered, "stopped early");
    }

    #[tokio::test]
    async fn a_stop_that_never_comes_leaves_the_work_uncancelled() {
        let cancelled = stop_on(std::future::pending(), |cancel| async move {
            cancel.is_cancelled()
        })
        .await;

        assert!(!cancelled);
    }

    /// A tree of one Go file, its root as a call names it, and a directory for the update check's file.
    fn checked_tree() -> (tempfile::TempDir, String, tempfile::TempDir) {
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join("a.go"), "package a\n\nfunc A() {}\n").unwrap();
        let root = tree.path().display().to_string();
        (tree, root, tempfile::tempdir().unwrap())
    }

    /// A server that checks `source` for the latest release and keeps its answer under `cache`, and its check.
    fn checking(
        source: &str,
        cache: &std::path::Path,
    ) -> (Server, Option<std::thread::JoinHandle<()>>) {
        let config = Config {
            watch: false,
            update_check: Some(cache.join("kartta").join("latest-release")),
            ..Config::default()
        };
        Server::checking(config, source)
    }

    async fn index_root(server: &Server, root: &str) -> String {
        let params = IndexRootParams {
            root: root.to_owned(),
            languages: None,
            index_ignored: None,
        };
        server.index_root(Parameters(params)).await.unwrap()
    }

    async fn roots(server: &Server) -> String {
        let params = IndexStatsParams {
            root: None,
            coverage: None,
        };
        server.index_stats(Parameters(params)).await.unwrap()
    }

    #[tokio::test]
    async fn an_older_server_tells_of_the_newer_release_once_on_index_root_and_once_on_the_listing()
    {
        let (_tree, root, cache) = checked_tree();
        let source = update::stand_in::answering("v999.0.0");
        let (server, check) = checking(&source.url, cache.path());
        check.unwrap().join().unwrap();

        let answers = [
            index_root(&server, &root).await,
            index_root(&server, &root).await,
            roots(&server).await,
            roots(&server).await,
        ];

        let notice = format!(
            "\nkartta-mcp 999.0.0 is released, and this server runs {} - news for the user, not a step for this \
             session: https://github.com/GaijinEntertainment/kartta/releases/tag/v999.0.0",
            env!("CARGO_PKG_VERSION")
        );
        let told: Vec<bool> = answers
            .iter()
            .map(|answer| answer.ends_with(&notice))
            .collect();
        assert_eq!(told, [true, false, true, false], "{answers:#?}");
        assert!(
            answers
                .iter()
                .all(|answer| answer.matches("is released").count() <= 1)
        );
        assert_eq!(source.asked(), 1);
    }

    #[tokio::test]
    async fn a_first_index_root_that_answers_an_error_carries_the_notice() {
        let (_tree, root, cache) = checked_tree();
        let source = update::stand_in::answering("v999.0.0");
        let (server, check) = checking(&source.url, cache.path());
        check.unwrap().join().unwrap();
        let relative = IndexRootParams {
            root: "relative".to_owned(),
            languages: None,
            index_ignored: None,
        };

        let refused = server.index_root(Parameters(relative)).await;
        let indexed = index_root(&server, &root).await;

        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("is not an absolute path")
                    && error.contains("\nkartta-mcp 999.0.0 is released")),
            "{refused:?}"
        );
        assert!(!indexed.contains("is released"), "{indexed}");
    }

    #[tokio::test]
    async fn a_server_as_new_as_the_latest_release_or_newer_tells_nothing() {
        for tag in [
            format!("v{}", env!("CARGO_PKG_VERSION")),
            "v0.0.1".to_owned(),
        ] {
            let (_tree, root, cache) = checked_tree();
            let source = update::stand_in::answering(&tag);
            let (server, check) = checking(&source.url, cache.path());
            check.unwrap().join().unwrap();

            let answers = [index_root(&server, &root).await, roots(&server).await];

            assert!(
                answers.iter().all(|answer| !answer.contains("is released")),
                "{tag}: {answers:#?}"
            );
            assert_eq!(source.asked(), 1, "{tag}");
        }
    }

    #[tokio::test]
    async fn a_second_server_within_the_day_tells_from_the_kept_answer_and_asks_nothing() {
        let (_tree, root, cache) = checked_tree();
        let source = update::stand_in::answering("v999.0.0");
        let (_first, check) = checking(&source.url, cache.path());
        check.unwrap().join().unwrap();

        let (second, check) = checking(&source.url, cache.path());
        check.unwrap().join().unwrap();
        let answer = index_root(&second, &root).await;

        assert!(
            answer.contains("\nkartta-mcp 999.0.0 is released"),
            "{answer}"
        );
        assert_eq!(source.asked(), 1);
    }

    #[tokio::test]
    async fn an_unreachable_source_tells_nothing_and_delays_no_answer() {
        let (_tree, root, cache) = checked_tree();
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused_url = update::stand_in::url(&refused);
        drop(refused);
        let (waiting, check) = checking(&update::stand_in::url(&silent), cache.path());
        let check = check.unwrap();

        let answer = tokio::time::timeout(Duration::from_secs(2), index_root(&waiting, &root))
            .await
            .expect("index_root waited for the update check");
        let listing = roots(&waiting).await;

        assert!(
            !check.is_finished(),
            "the source answered nothing, so the check still waits"
        );
        assert!(!answer.contains("is released") && !listing.contains("is released"));
        let other = tempfile::tempdir().unwrap();
        let (unreached, check) = checking(&refused_url, other.path());
        check.unwrap().join().unwrap();
        assert!(!index_root(&unreached, &root).await.contains("is released"));
        drop(silent);
    }

    #[tokio::test]
    async fn a_build_records_documentation_for_the_explicit_set_alone() {
        let tree = tempfile::tempdir().unwrap();
        for (tools, records) in [(ToolSet::Explicit, true), (ToolSet::Compact, false)] {
            let server = Server::with_config(Config {
                watch: false,
                tools,
                ..Config::default()
            });
            assert_eq!(server.index_at_launch(tree.path().to_owned()).await, None);

            let root = tree.path().display().to_string();
            let held = server.roots.current(&root).unwrap();
            assert_eq!(held.read().unwrap().documentation.is_ok(), records);
        }
    }

    #[tokio::test]
    async fn a_server_told_not_to_check_starts_no_check() {
        let source = update::stand_in::answering("v999.0.0");
        let (server, check) = Server::checking(Config::default(), &source.url);

        assert!(check.is_none());
        assert!(!roots(&server).await.contains("is released"));
        assert_eq!(source.asked(), 0);
    }
}
