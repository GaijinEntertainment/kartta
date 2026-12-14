//! The compact tool set, served under [`ToolSet::Compact`](crate::ToolSet::Compact): a few tools with plain-line
//! answers. Each tool is a file beside this one, with its renderer in a file of its own below it, and joins the set in
//! [`Server::compact_router`]. Every tool shares what this file holds: the reading of a call's arguments, the marks of
//! its `tools/list` entry, and the instructions.

mod index_stats;

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{JsonObject, MetaObject};
use serde_json::{Value, json};

use super::Server;

/// The instructions the compact set's `initialize` answer carries. They name the tools of the whole set.
pub(super) const INSTRUCTIONS: &str = "This session has the kartta MCP server: a syntactic code-intelligence \
    index and code graph of the working \
    directory. Use it for code navigation and analysis: where things are, what uses what, how one part reaches \
    another.\n\nSearching for a symbol's name as text is the habit to drop here. A text search returns every line \
    that spells the name, comments, strings and namesakes included, one level of callers per search. The graph \
    answers for the one symbol you mean.\n\n- Who calls, references, implements or imports a symbol or a file, and \
    where a type, a field or a constant is read, written or constructed: call find_usages before any text search of \
    the name. Its depth follows callers of callers, up to three levels.\n- Whether one function reaches another, and \
    through which functions: find_call_path.\n- The code of a function, method, type or constant: read_definitions, \
    by name, without knowing the file; it returns the bytes a file read returns. Given a file path, the outline of \
    its definitions.\n- Text that is not a symbol, such as a message, a key or a pattern: grep. File names and \
    directory listings: glob. Use them in place of shell grep, rg, find and ls and the built-in search tools; each \
    takes several patterns in one call.\n- Whether an index is built, building or failed: index_stats. Other calls \
    wait for a build.\n\nThe files you are going to change are different: read those as you normally would.\n\nThe \
    graph is built from syntax, with no compiler behind it: a close approximation, not exact. An answer says where \
    it approximates: it marks a use it bound loosely and counts the uses it could not bind. A list of usages can \
    still miss one; where completeness matters, confirm with one grep for the name after find_usages, not in place \
    of it.\n\nCalls answer for the repository this session works in. An absolute path in an argument, or root, asks \
    another repository or git worktree, which is indexed on first use. Where one name exists in several languages, \
    language picks one.";

/// The names a call's `root` is read by: the schema's, and those an agent guesses for it.
const ROOT_NAMES: [&str; 4] = ["root", "repo", "repository", "cwd"];

/// What every compact tool's schema says of `root`.
const ROOT: &str = "Another repository or git worktree, as an absolute path. Default: the one this session works in.";

impl Server {
    /// The tools of the compact set.
    pub(super) fn compact_router() -> ToolRouter<Self> {
        Self::index_stats_router()
    }
}

/// The arguments of a compact call. An argument is read by any of the names an agent guesses for it, and a call is
/// never refused for its arguments: an unknown one is left unread, and one of another type is read as left out.
#[derive(Debug)]
struct Arguments(JsonObject);

impl Arguments {
    /// The first string of `names` that is not blank.
    fn string(&self, names: &[&str]) -> Option<String> {
        names
            .iter()
            .filter_map(|name| self.0.get(*name)?.as_str())
            .find(|text| !text.trim().is_empty())
            .map(str::to_owned)
    }
}

/// The input schema of a compact tool: an object of `properties` and `root`, which every compact tool takes, with
/// `required` naming what a call needs.
fn schema(required: &[&str], properties: Vec<(&str, Value)>) -> Arc<JsonObject> {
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
    if !required.is_empty() {
        schema.insert("required".to_owned(), json!(required));
    }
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
