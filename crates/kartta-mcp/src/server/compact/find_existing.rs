//! `find_existing` of the compact set: the code of the tree that may already serve a need, asked for in several
//! phrasings.

mod render;

use std::sync::Arc;

use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use super::{Arguments, loaded_upfront, schema};
use crate::server::compact::grep::number;
use crate::server::{MOST_PLACES, PHRASINGS, PLACES, Server, existing, worded};

/// The names a call's phrasings are read by: the schema's, and those an agent guesses for it.
const PHRASING_NAMES: [&str; 4] = ["phrasings", "phrasing", "query", "queries"];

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
                            "Most packages or files listed: {PLACES} by default, up to {MOST_PLACES}."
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
        let phrasings = match worded(arguments.strings(&PHRASING_NAMES)) {
            Ok(phrasings) => phrasings,
            Err(line) => return Ok(line),
        };
        let limit = number(&arguments, &["limit"]);
        self.compact_answer(root, move |indexed| {
            existing(indexed, &phrasings, limit).map_or_else(
                |line| line,
                |existing| render::existing(&existing, phrasings.len()),
            )
        })
        .await
    }
}

fn requiring_phrasings(schema: Arc<JsonObject>) -> Arc<JsonObject> {
    let mut schema = Arc::unwrap_or_clone(schema);
    schema.insert("required".to_owned(), json!(["phrasings"]));
    Arc::new(schema)
}
