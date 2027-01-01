//! The compact tool set, served under [`ToolSet::Compact`](crate::ToolSet::Compact): a few tools with plain-line
//! answers. Each tool is a file beside this one, with its renderer in a file of its own below it, and joins the set in
//! [`Server::compact_router`]. Every tool shares what this file holds: the reading of a call's arguments, the
//! repository a call answers for, the wait for that repository's build, the marks of a tool's `tools/list` entry, and
//! the instructions.

mod find_call_path;
mod find_usages;
mod glob;
mod grep;
mod index_stats;
mod read_definitions;

use std::borrow::Cow;
use std::fmt::Write;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{JsonObject, MetaObject};
use serde_json::{Value, json};

use super::{GREP_LINE_BYTES, Server, query};
use crate::languages::CATALOG;
use crate::paths::GLOB_CHARACTERS;
use crate::render::{ECHOED_BYTES, UnrecordedDefinitions, echoed, unrecorded_definition_lines};
use crate::state::{Dropped, Full, Indexed, Request, Served, Started, Unready};

/// The index a call answers from, or the line that answers in its place.
type Held = Result<Arc<Served>, String>;

/// The instructions the compact set's `initialize` answer carries. They name the tools of the whole set.
pub(super) const INSTRUCTIONS: &str = "This session has the kartta MCP server: a syntactic code-intelligence index and \
    code graph. Use it for code navigation and analysis: where things are, what uses what, how one part reaches \
    another.\n\nSearching for a symbol's name as text is the habit to drop here. A text search returns every line that \
    spells the name, comments, strings and namesakes included, one level of callers per search. The graph answers for \
    the one symbol you mean.\n\n- Who calls, references, implements or imports a symbol or a file, and where a type, a \
    field or a constant is read, written or constructed: call find_usages before any text search of the name. Its \
    depth follows callers of callers, up to three levels.\n- Whether one function reaches another, and through which \
    functions: find_call_path.\n- The code of a function, method, type or constant: read_definitions, by name, without \
    knowing the file; it returns the bytes a file read returns. Given a file path, the outline of its definitions.\n- \
    Text that is not a symbol, such as a message, a key or a pattern: grep. File names and directory listings: glob. \
    Use them in place of shell grep, rg, find and ls and the built-in search tools; each takes several patterns in one \
    call.\n- Whether an index is built, building or failed: index_stats. Other calls wait for a build.\n\nThe files \
    you are going to change are different: read those as you normally would.\n\nThe graph is built from syntax, with \
    no compiler behind it: a close approximation, not exact. An answer says where it approximates: it marks a use it \
    bound loosely and lists the uses it could not bind. A list of usages can still miss one.\n\nEach answer names the \
    repository it read, by default the one the server started in. In another checkout or git worktree, pass root or \
    absolute paths; each is indexed on first use. Where a name exists in several languages, language picks one.";

/// The names a call's `root` is read by: the schema's, and those an agent guesses for it.
const ROOT_NAMES: [&str; 4] = ["root", "repo", "repository", "cwd"];

/// How long a call waits for the build of its repository before it answers what `index_stats` shows of it: Claude Code
/// waits about 28 hours for a tool call, and a build of millions of files takes minutes.
pub(super) const BUILD_WAIT: Duration = Duration::from_mins(15);

/// What a call answers when it names no repository and the server has no default one: no launch root, and no
/// repository [`Server::work_in`] took.
const NO_REPOSITORY: &str = "no repository to answer for - the server has no default repository; pass root, the \
                             absolute path of a repository or a git worktree, or launch kartta-mcp in the repository \
                             or with it as its argument";

/// The call that reads the tree of an index again, as a compact answer names it.
const REREAD: &str = "index_stats with root and refresh: true";

/// What every compact tool's schema says of `root`.
const ROOT: &str =
    "Another repository or git worktree, as an absolute path; default: this session's.";

impl Server {
    /// The tools of the compact set.
    pub(super) fn compact_router() -> ToolRouter<Self> {
        Self::glob_router()
            + Self::grep_router()
            + Self::index_stats_router()
            + Self::find_call_path_router()
            + Self::read_definitions_router()
            + Self::find_usages_router()
    }

    /// The repository a call answers for: the `root` it names, else the repository of the first absolute path an
    /// argument names, else the launch root or the repository [`Server::work_in`] took; or the line that answers a
    /// call that names none of them.
    ///
    /// A path names the root the server holds, the launch root included, that holds it, the longest such root first,
    /// else the nearest directory above it that holds a `.git`, a file in a git worktree. A path neither names is no
    /// repository, and the next one is read.
    fn repository(&self, arguments: &Arguments) -> Result<PathBuf, String> {
        if let Some(root) = arguments.string(&ROOT_NAMES) {
            let path = PathBuf::from(&root);
            if !path.is_absolute() {
                return Err(format!(
                    "root {root:?} is not an absolute path - pass the absolute path of a repository or a git worktree"
                ));
            }
            return Ok(path);
        }
        let launch = self.launch.get();
        let mut held = self.roots.paths();
        held.extend(launch.cloned());
        let named = arguments.strings_within().iter().find_map(|text| {
            let path = named_path(text)?;
            held.iter()
                .filter(|root| path.starts_with(root))
                .max_by_key(|root| root.as_os_str().len())
                .cloned()
                .or_else(|| top(&path))
        });
        named
            .or_else(|| launch.cloned())
            .ok_or_else(|| NO_REPOSITORY.to_owned())
    }

    /// Answers a call about `root` with what `answer` reads from its index, opened by `[repository <root>]`. A root the
    /// server holds no index of, whose last build failed, or whose index a refresh broke, is built first, and a build
    /// under way is waited for, up to [`Server::build_wait`]: a wait that runs out, a failed build, and a build the
    /// bound on roots refuses answer the root's `index_stats` line instead, as a root that names no readable directory
    /// answers why, and an index a refresh breaks while the call reads it answers that the next call builds it again. A
    /// build that drops a held root to stay within the bound ends the answer with a line that names it. Only a failure
    /// of the server itself is the error.
    async fn compact_answer<F>(&self, root: PathBuf, answer: F) -> Result<String, String>
    where
        F: FnOnce(&Indexed) -> String + Send + 'static,
    {
        let mut text = format!("[repository {}]\n", root.display());
        let (held, dropped) = self.held_or_built(root).await?;
        text.push_str(&match held {
            Ok(served) => {
                let answer = move |indexed: &Indexed| Ok(answer(indexed));
                match query(Arc::clone(&served), REREAD, answer).await {
                    Err(error) if served.is_broken() => {
                        index_stats::render::broken(&served, &error)
                    }
                    answered => answered?,
                }
            }
            Err(line) => line,
        });
        if let Some(dropped) = dropped {
            text.push('\n');
            text.push_str(&index_stats::render::dropped(&dropped));
        }
        Ok(text)
    }

    /// The index of `root`, once it is built: at once when the server holds it unbroken, else after the build this
    /// starts or joins, or the line that answers in place of an index; with the root the build dropped to stay within
    /// the bound.
    async fn held_or_built(&self, root: PathBuf) -> Result<(Held, Option<Dropped>), String> {
        let asked = root.display().to_string();
        if let Ok(served) = self.roots.served(&asked)
            && !served.is_broken()
        {
            return Ok((Ok(served), None));
        }
        let (root, readable) = tokio::task::spawn_blocking(move || {
            let readable = std::fs::read_dir(&root).map(drop);
            (root, readable)
        })
        .await
        .map_err(|error| format!("the root check stopped before it answered: {error}"))?;
        if let Err(error) = readable {
            return Ok((
                Err(format!(
                    "{asked}: cannot be indexed: {error} - name the absolute path of a readable directory"
                )),
                None,
            ));
        }
        let request = Request {
            root,
            languages: CATALOG.to_build(None),
            index_ignored: false,
        };
        let started = match self.roots.start(request, self.config.build_options(false)) {
            Ok(started) => started,
            Err(Full { bound, held }) => {
                return Ok((
                    Err(format!(
                        "{asked}: not indexed - every root the server holds is still building, and \
                         KARTTA_MAX_ROOTS={bound} bounds them: {held}; call again once index_stats shows one built"
                    )),
                    None,
                ));
            }
        };
        let launch = self.launch.get().map(PathBuf::as_path);
        let Started {
            mut outcome,
            root,
            dropped,
        } = started;
        let Ok(built) =
            tokio::time::timeout(self.build_wait, outcome.wait_for(Option::is_some)).await
        else {
            let held = root.display().to_string();
            let held = self
                .roots
                .served(&held)
                .map_err(|unready| index_stats::render::waited(&unready, launch, self.build_wait));
            return Ok((held, dropped));
        };
        let built = built
            .map_err(|_| "the build stopped before it answered".to_owned())?
            .clone();
        let held = match built {
            Some(Ok(served)) => Ok(served),
            Some(Err(error)) => {
                let failed = Unready::Failed { root: asked, error };
                Err(index_stats::render::unready(&failed, launch))
            }
            None => return Err("the build answered nothing".to_owned()),
        };
        Ok((held, dropped))
    }
}

/// The arguments of a compact call. An argument is read by any of the names an agent guesses for it, and a call is
/// never refused for its arguments: an unknown one is left unread, and one of another type is read as left out.
#[derive(Debug)]
struct Arguments(JsonObject);

impl Arguments {
    /// The strings the arguments of `names` hold, in the order of `names`: a string, each string of an array, or each
    /// string of an array that a string spells in JSON.
    fn strings(&self, names: &[&str]) -> Vec<String> {
        let mut strings = Vec::new();
        for value in names.iter().filter_map(|name| self.0.get(*name)) {
            match value {
                Value::String(text) => match spelled_array(text) {
                    Some(spelled) => strings.extend(spelled),
                    None => strings.push(text.clone()),
                },
                Value::Array(items) => {
                    strings.extend(items.iter().filter_map(Value::as_str).map(str::to_owned));
                }
                _ => {}
            }
        }
        strings
    }

    /// Every string the arguments hold, those inside an array or an object included, and those of an array a string
    /// spells in JSON, in the order they are held.
    fn strings_within(&self) -> Vec<Cow<'_, str>> {
        fn gather<'v>(value: &'v Value, strings: &mut Vec<Cow<'v, str>>) {
            match value {
                Value::String(text) => match spelled_array(text) {
                    Some(spelled) => strings.extend(spelled.into_iter().map(Cow::Owned)),
                    None => strings.push(Cow::Borrowed(text)),
                },
                Value::Array(items) => items.iter().for_each(|item| gather(item, strings)),
                Value::Object(named) => named.values().for_each(|item| gather(item, strings)),
                _ => {}
            }
        }
        let mut strings = Vec::new();
        self.0
            .values()
            .for_each(|value| gather(value, &mut strings));
        strings
    }

    /// The first string of `names` that is not blank.
    fn string(&self, names: &[&str]) -> Option<String> {
        names
            .iter()
            .filter_map(|name| self.0.get(*name)?.as_str())
            .find(|text| !text.trim().is_empty())
            .map(str::to_owned)
    }
}

/// The strings of the JSON array `text` spells, or `None` when it spells none.
fn spelled_array(text: &str) -> Option<Vec<String>> {
    if !text.trim_start().starts_with('[') {
        return None;
    }
    serde_json::from_str(text).ok()
}

/// The absolute path `text` names, read past a `Name@` before it and a `:line` or `:start-end` after it, and up to the
/// directory above its first glob character; `None` when it names none. The whole text is read first, so a path that
/// holds an `@` is read whole, then what follows each `@`. Only digits after the last `:` are lines, so the drive
/// colon of a Windows path stays in it; absolute is decided as the platform decides it, a drive or a share on Windows.
fn named_path(text: &str) -> Option<PathBuf> {
    let after_names = text.match_indices('@').map(|(at, _)| &text[at + 1..]);
    std::iter::once(text).chain(after_names).find_map(|part| {
        let part = part.trim();
        let part = part
            .rsplit_once(':')
            .filter(|(_, lines)| {
                !lines.is_empty() && lines.split('-').all(|bound| bound.parse::<u32>().is_ok())
            })
            .map_or(part, |(path, _)| path);
        let literal = part.find(GLOB_CHARACTERS).map_or(part, |glob| {
            part[..glob]
                .rfind(['/', MAIN_SEPARATOR])
                .map_or("", |slash| &part[..slash])
        });
        let path = Path::new(literal);
        path.is_absolute().then(|| path.to_owned())
    })
}

/// The nearest directory at or above `path` that holds a `.git`, a directory or the file of a git worktree.
pub(super) fn top(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok())
        .map(Path::to_owned)
}

/// The path argument `text` read from `root` as [`from_root_as_written`] reads it, with each `\` read as `/` first on
/// Windows, as [`crate::paths::separated`] reads one.
fn from_root(root: &Path, text: &str) -> String {
    from_root_as_written(root, &crate::paths::separated(text))
}

/// `text` read from `root`: the rest of an absolute path inside it, its names joined by `/` as the index spells
/// them and a trailing separator kept, `""` for `root` itself, and any other text with a leading `/` and `./`
/// dropped. Inside `root` is decided by whole names, as [`Path::strip_prefix`] reads them, so on Windows a drive
/// letter and either separator spell the same path.
fn from_root_as_written(root: &Path, text: &str) -> String {
    let Ok(rest) = Path::new(text).strip_prefix(root) else {
        return text
            .trim_start_matches('/')
            .trim_start_matches("./")
            .to_owned();
    };
    let mut path = rest
        .components()
        .filter_map(|name| name.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/");
    if !path.is_empty() && text.ends_with(['/', MAIN_SEPARATOR]) {
        path.push('/');
    }
    path
}

/// How many bytes of quoted items the line that names the items a call left out holds at most.
const LEFT_OUT_BYTES: usize = 1000;

/// The line that names the items a call named past the count it answers, `one` or `many` naming them, quoted, as many
/// as fit [`LEFT_OUT_BYTES`] and a count of the rest past one named, and that a call of their own answers them; `None`
/// when there are none.
fn left_out_line(items: &[String], one: &str, many: &str) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let mut line = format!(
        "({} left out - call again with them",
        counted(items.len(), one, many)
    );
    let mut named = 0;
    let mut bytes = 0;
    for item in items {
        let quoted = format!(" {item:?}");
        if bytes + quoted.len() > LEFT_OUT_BYTES {
            break;
        }
        bytes += quoted.len();
        line.push_str(if named == 0 { ":" } else { "," });
        line.push_str(&quoted);
        named += 1;
    }
    if named > 0 && named < items.len() {
        let _ = write!(line, " and {} more", items.len() - named);
    }
    line.push(')');
    Some(line)
}

/// Ends `answer`, outside its budget, with what the graphs of `gaps` hold no definition of, a line per graph.
fn push_unrecorded_definitions<'a>(
    answer: &mut String,
    gaps: impl IntoIterator<Item = &'a UnrecordedDefinitions<'a>>,
) {
    for (at, line) in unrecorded_definition_lines(gaps).iter().enumerate() {
        let _ = write!(answer, "{}({line})", if at == 0 { "\n\n" } else { "\n" });
    }
}

/// `count` and the noun it counts, `one` for a count of 1 and `many` for any other.
fn counted(count: usize, one: &str, many: &str) -> String {
    let noun = if count == 1 { one } else { many };
    format!("{count} {noun}")
}

/// The line that ends an answer showing a line cut to at most `shown` of its bytes, which `[... omitted N bytes]`
/// marks: no excerpt shows such a line whole, and a grep shows the bytes around each pattern's first match on a line.
fn line_cut_line(shown: usize) -> String {
    format!(
        "(a line marked [... omitted N bytes] shows at most {shown} of its bytes, and no excerpt shows it whole: grep \
         shows up to {GREP_LINE_BYTES} bytes around each pattern's first match on a line)"
    )
}

/// The input schema of a compact tool: an object of `properties` and `root`, which every compact tool takes, none of
/// them required, since a call that lacks what it needs answers a line that names it.
fn schema(properties: Vec<(&str, Value)>) -> Arc<JsonObject> {
    let mut named: JsonObject = properties
        .into_iter()
        .map(|(name, property)| (name.to_owned(), property))
        .collect();
    named.insert(
        "root".to_owned(),
        json!({"type": "string", "description": ROOT}),
    );
    let mut schema = JsonObject::new();
    schema.insert("type".to_owned(), json!("object"));
    schema.insert("properties".to_owned(), Value::Object(named));
    Arc::new(schema)
}

/// The `_meta` of every compact tool: Claude Code loads a tool marked `anthropic/alwaysLoad` with the session, where it
/// defers every other MCP tool until a tool search, and a user's own setting overrides the mark.
fn loaded_upfront() -> MetaObject {
    let mut meta = JsonObject::new();
    meta.insert("anthropic/alwaysLoad".to_owned(), Value::Bool(true));
    MetaObject(meta)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::*;
    use crate::config::Config;

    /// A server that holds one root, unwatched, with `first` built at launch, and the index of `first` held as a query
    /// holds it: a build of another root waits until it is dropped.
    async fn holding(first: &Path) -> (Server, Arc<Served>) {
        let server = Server::with_config(Config {
            watch: false,
            max_roots: NonZeroUsize::MIN,
            ..Config::default()
        });
        assert_eq!(server.index_at_launch(first.to_owned()).await, None);
        let held = server.roots.current(&first.display().to_string()).unwrap();
        (server, held)
    }

    /// The line that ends an answer of the unwatched index of a server `holding` built.
    const UNFOLLOWED: &str = "\nthe index does not follow the tree, so what changed since it last read the tree is \
                              missing here - call index_stats with root and refresh: true";

    /// The line a call ends with when its build dropped `first`, the root `holding` built.
    fn dropping(first: &Path) -> String {
        format!(
            "\nthis call dropped {:?} to stay within KARTTA_MAX_ROOTS=1 roots, the root a call named least recently - \
             a call that names it indexes it again",
            first.display().to_string()
        )
    }

    #[tokio::test]
    async fn a_call_on_a_root_whose_build_waits_answers_once_the_build_ends() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (server, held) = holding(first.path()).await;
        let asked = server.clone();
        let root = second.path().to_owned();

        let mut answering = tokio::spawn(async move {
            asked
                .compact_answer(root, |indexed| indexed.root.clone())
                .await
        });
        let early = tokio::time::timeout(Duration::from_millis(200), &mut answering).await;
        drop(held);
        let answer = tokio::time::timeout(Duration::from_secs(10), answering)
            .await
            .expect("the call answered once the build ended")
            .unwrap();

        assert!(early.is_err(), "the call answered before the build ended");
        let shown = second.path().display();
        let dropped = dropping(first.path());
        assert_eq!(
            answer,
            Ok(format!(
                "[repository {shown}]\n{shown}{UNFOLLOWED}{dropped}"
            ))
        );
    }

    #[tokio::test]
    async fn a_call_during_a_build_index_at_launch_started_joins_it_and_answers_from_it() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (server, held) = holding(first.path()).await;
        let launched = tokio::spawn(server.index_at_launch(second.path().to_owned()));
        let asked = server.clone();
        let root = second.path().to_owned();

        let mut answering = tokio::spawn(async move {
            asked
                .compact_answer(root, |indexed| indexed.root.clone())
                .await
        });
        let early = tokio::time::timeout(Duration::from_millis(200), &mut answering).await;
        drop(held);
        let answer = tokio::time::timeout(Duration::from_secs(10), answering)
            .await
            .expect("the call answered once the build ended")
            .unwrap();

        assert!(early.is_err(), "the call answered before the build ended");
        let shown = second.path().display();
        assert_eq!(
            answer,
            Ok(format!("[repository {shown}]\n{shown}{UNFOLLOWED}"))
        );
        assert_eq!(
            launched.await.unwrap(),
            None,
            "the call replaced the build it should have joined"
        );
    }

    #[tokio::test]
    async fn a_wait_that_runs_out_answers_the_index_stats_line_of_the_root() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut server, held) = holding(first.path()).await;
        server.build_wait = Duration::from_millis(50);

        let answer = server
            .compact_answer(second.path().to_owned(), |indexed| indexed.root.clone())
            .await;
        drop(held);

        let (shown, dropped) = (second.path().display(), dropping(first.path()));
        assert_eq!(
            answer,
            Ok(format!(
                "[repository {shown}]\n{shown}: building, not started yet, 0 s so far\nthis call waited 0 s for the \
                 build, which goes on - call again to wait for it{dropped}"
            ))
        );
    }

    #[tokio::test]
    async fn a_call_past_a_bound_of_building_roots_names_the_roots_that_build() {
        let roots = [(); 3].map(|()| tempfile::tempdir().unwrap());
        let (server, held) = holding(roots[0].path()).await;
        let request = Request {
            root: roots[1].path().to_owned(),
            languages: CATALOG.to_build(None),
            index_ignored: false,
        };
        let building = server
            .roots
            .start(request, server.config.build_options(false))
            .unwrap();

        let answer = server
            .compact_answer(roots[2].path().to_owned(), |indexed| indexed.root.clone())
            .await;
        drop(held);

        let (shown, builds) = (
            roots[2].path().display(),
            roots[1].path().display().to_string(),
        );
        assert_eq!(
            answer,
            Ok(format!(
                "[repository {shown}]\n{shown}: not indexed - every root the server holds is still building, and \
                 KARTTA_MAX_ROOTS=1 bounds them: {builds:?} (building); call again once index_stats shows one built"
            ))
        );
        let mut outcome = building.outcome;
        drop(outcome.wait_for(Option::is_some).await.unwrap());
    }

    #[tokio::test]
    async fn a_root_that_names_no_readable_directory_answers_why_and_drops_no_root() {
        let (first, gone) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (server, held) = holding(first.path()).await;
        drop(held);
        let root = gone.path().join("gone");

        let answer = server
            .compact_answer(root.clone(), |indexed| indexed.root.clone())
            .await;

        let shown = root.display();
        assert!(
            answer
                .as_ref()
                .is_ok_and(|answer| answer.starts_with(&format!(
                    "[repository {shown}]\n{shown}: cannot be indexed: "
                ))),
            "{answer:?}"
        );
        assert_eq!(server.roots.paths(), [first.path().to_owned()]);
    }

    /// An absolute directory to spell the paths of a test in, as the platform spells one.
    #[cfg(unix)]
    const ABSOLUTE: &str = "/r";
    #[cfg(windows)]
    const ABSOLUTE: &str = r"C:\r";

    #[test]
    fn a_named_path_reads_past_a_name_its_lines_and_its_globs() {
        let named = |text: &str| named_path(text).map(|path| path.display().to_string());
        let at = |rest: &str| format!("{ABSOLUTE}{MAIN_SEPARATOR}{rest}");

        assert_eq!(
            named(&format!("Greet@{}:10-40", at("pkg/a.go"))),
            Some(at("pkg/a.go"))
        );
        assert_eq!(named(&at("src/**/*.rs")), Some(at("src")));
        assert_eq!(named(&format!("{}:7", at("a.go"))), Some(at("a.go")));
        assert_eq!(named("pkg/a.go"), None);
        assert_eq!(named("**/x"), None);
        assert_eq!(
            named(&at("node_modules/@scope/a.ts")),
            Some(at("node_modules/@scope/a.ts"))
        );
        assert_eq!(
            named(&format!("Greet@{}:3", at("@scope/a.ts"))),
            Some(at("@scope/a.ts"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_named_path_on_windows_keeps_its_drive_colon_and_reads_either_separator() {
        let named = |text: &str| named_path(text).map(|path| path.display().to_string());

        assert_eq!(
            named(r"Greet@C:\r\pkg\a.go:10-40").as_deref(),
            Some(r"C:\r\pkg\a.go")
        );
        assert_eq!(named("C:/r/pkg/a.go:7").as_deref(), Some("C:/r/pkg/a.go"));
        assert_eq!(named(r"C:\r\src\**\*.rs").as_deref(), Some(r"C:\r\src"));
        assert_eq!(
            named(r"\\host\share\a.go:3").as_deref(),
            Some(r"\\host\share\a.go")
        );
        assert_eq!(named("/r/pkg/a.go"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_named_path_on_unix_reads_no_drive_as_absolute() {
        assert_eq!(named_path(r"C:\r\pkg\a.go:10"), None);
        assert_eq!(named_path("C:/r/pkg/a.go"), None);
    }

    #[test]
    fn a_path_read_from_the_root_joins_its_names_by_a_slash_and_keeps_a_trailing_one() {
        let root = Path::new(ABSOLUTE);
        let at = |rest: &str| format!("{ABSOLUTE}{MAIN_SEPARATOR}{rest}");

        assert_eq!(from_root(root, &at("src/**/*.rs")), "src/**/*.rs");
        assert_eq!(
            from_root(root, &format!("{}{MAIN_SEPARATOR}", at("lib"))),
            "lib/"
        );
        assert_eq!(from_root(root, ABSOLUTE), "");
        assert_eq!(from_root(root, "./pkg/a.go"), "pkg/a.go");
        assert_eq!(from_root(root, "/pkg/"), "pkg/");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_read_from_the_root_on_unix_keeps_a_backslash_as_a_character_of_a_name() {
        let root = Path::new(ABSOLUTE);

        assert_eq!(
            from_root(root, r"odd\dir/odd\name.go"),
            r"odd\dir/odd\name.go"
        );
        assert_eq!(from_root(root, r"odd\"), r"odd\");
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_path_read_from_the_root_takes_either_separator() {
        let root = Path::new(r"C:\r");

        assert_eq!(from_root(root, r"C:\r\src\**\*.rs"), "src/**/*.rs");
        assert_eq!(from_root(root, "C:/r/lib/"), "lib/");
        assert_eq!(from_root(root, r"C:\r\lib\"), "lib/");
        assert_eq!(from_root(root, r"cmd\app\"), "cmd/app/");
        assert_eq!(from_root(root, r".\pkg\a.go"), "pkg/a.go");
    }

    #[test]
    fn the_strings_within_the_arguments_read_an_array_a_string_spells() {
        let arguments = Arguments(
            json!({"patterns": "[\"/r/a/\", \"b\"]", "deep": [{"x": "c"}]})
                .as_object()
                .cloned()
                .unwrap(),
        );

        assert_eq!(arguments.strings_within(), ["c", "/r/a/", "b"]);
    }
}
