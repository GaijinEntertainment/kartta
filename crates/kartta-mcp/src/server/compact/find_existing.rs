//! `find_existing` of the compact set: the code of the tree that may already serve a need, asked for in several
//! phrasings.

mod render;

use std::sync::Arc;

use kartta_legend::find_existing;
use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use super::{Arguments, loaded_upfront, schema};
use crate::server::Server;
use crate::server::compact::grep::number;
use crate::state::Indexed;

/// The fewest phrasings a call takes.
const PHRASINGS: usize = 3;

/// How many places an answer lists by default.
const LIMIT: usize = 10;

/// How many places an answer lists at most, which keeps it within 20,000 bytes where its paths take 90 bytes at most: a
/// place takes 1,300 bytes beside its paths.
const MOST_LIMIT: usize = 12;

/// The names a call's phrasings are read by: the schema's, and those an agent guesses for it.
const PHRASING_NAMES: [&str; 4] = ["phrasings", "phrasing", "query", "queries"];

/// What a call with fewer phrasings answers.
const MISSING: &str = "find_existing needs phrasings, a list of at least 3 descriptions of what the code does, each in \
                       other words";

#[tool_router(router = find_existing_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "find_existing",
        description = "Before you write a helper, a type or a package: find the code of this repository that may \
                       already do it, by what it does.",
        input_schema = requiring_phrasings(schema(
            vec![
                (
                    "phrasings",
                    json!({
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": PHRASINGS,
                        "description": "What the code does, each time in other words: the task, a likely name, the \
                                        domain's term. Five find more than three."
                    })
                ),
                (
                    "limit",
                    json!({
                        "type": "integer",
                        "description": format!(
                            "Most packages or files listed: {LIMIT} by default, up to {MOST_LIMIT}."
                        )
                    })
                ),
            ]
        )),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_find_existing(&self, arguments: JsonObject) -> Result<String, String> {
        let arguments = Arguments(arguments);
        let root = match self.repository(&arguments) {
            Ok(root) => root,
            Err(line) => return Ok(line),
        };
        let mut phrasings = arguments.strings(&PHRASING_NAMES);
        phrasings.retain(|phrasing| phrasing.contains(char::is_alphanumeric));
        if phrasings.len() < PHRASINGS {
            return Ok(MISSING.to_owned());
        }
        let limit = number(&arguments, &["limit"])
            .unwrap_or(LIMIT)
            .clamp(1, MOST_LIMIT);
        self.compact_answer(root, move |indexed| answer(indexed, &phrasings, limit))
            .await
    }
}

fn requiring_phrasings(schema: Arc<JsonObject>) -> Arc<JsonObject> {
    let mut schema = Arc::unwrap_or_clone(schema);
    schema.insert("required".to_owned(), json!(["phrasings"]));
    Arc::new(schema)
}

fn answer(indexed: &Indexed, phrasings: &[String], limit: usize) -> String {
    let documentation = match &indexed.documentation {
        Ok(documentation) => documentation,
        Err(reason) => return format!("find_existing has no documentation to search: {reason}"),
    };
    let phrasings: Vec<&str> = phrasings.iter().map(String::as_str).collect();
    match find_existing(&indexed.engine, documentation, &phrasings, limit) {
        Ok(existing) => render::existing(&existing, phrasings.len()),
        Err(error) => {
            format!("find_existing cannot use the documentation it keeps on disk: {error}")
        }
    }
}
