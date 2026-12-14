//! `index_stats` of the compact set: each repository the server holds, with the state of its index.

pub(super) mod render;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};

use super::{Arguments, ROOT_NAMES, loaded_upfront, schema};
use crate::server::{Server, answer_from};
use crate::state::{Served, Unready};
use crate::update::Told;

#[tool_router(router = index_stats_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "index_stats",
        description = "Show each repository the server holds: whether its index is built, building or failed, the \
                       files and symbols of each language family, and whether it follows file changes. root narrows \
                       it to one repository.",
        input_schema = schema(Vec::new()),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_index_stats(&self, arguments: JsonObject) -> Result<String, String> {
        let launch = self.launch.get().map(PathBuf::as_path);
        let Some(root) = Arguments(arguments).string(&ROOT_NAMES) else {
            let mut answer = String::new();
            for held in self.roots.listed() {
                if !answer.is_empty() {
                    answer.push('\n');
                }
                answer.push_str(&self.held_lines(held, launch).await);
            }
            if answer.is_empty() {
                answer.push_str(render::NOTHING_HELD);
            }
            return Ok(self.noticed(answer, Told::Roots));
        };
        if !Path::new(&root).is_absolute() {
            return Ok(render::relative(&root));
        }
        match self.roots.served(&root) {
            Err(Unready::Unheld(_)) => Ok(render::unheld(&root)),
            held => Ok(self.held_lines(held, launch).await),
        }
    }
}

impl Server {
    /// The lines of a root the server holds, `held`: its index's, the state it holds in place of one, or why its index
    /// cannot answer.
    async fn held_lines(
        &self,
        held: Result<Arc<Served>, Unready>,
        launch: Option<&Path>,
    ) -> String {
        let served = match held {
            Ok(served) => served,
            Err(unready) => return render::unready(&unready, launch),
        };
        let default = launch == Some(served.root());
        answer_from(Arc::clone(&served), move |indexed| {
            Ok(render::built(indexed, default))
        })
        .await
        .unwrap_or_else(|error| render::broken(&served, &error))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::Config;

    #[tokio::test]
    async fn an_index_that_cannot_answer_is_a_line_named_or_listed() {
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join("a.go"), "package a\n\nfunc A() {}\n").unwrap();
        let server = Server::with_config(Config {
            watch: false,
            ..Config::default()
        });
        assert_eq!(server.index_at_launch(tree.path().to_owned()).await, None);
        let root = tree.path().display().to_string();
        server.roots.current(&root).unwrap().poison();
        let named = json!({"root": root}).as_object().unwrap().clone();

        let named = server.compact_index_stats(named).await;
        let listed = server.compact_index_stats(JsonObject::new()).await;

        let broken = format!(
            "{root}: broken: a refresh panicked partway, so the index may hold half of it - a call that names it \
             builds it again"
        );
        assert_eq!(named.as_ref(), Ok(&broken));
        assert_eq!(listed.as_ref(), Ok(&broken));
    }

    #[tokio::test]
    async fn a_call_on_an_index_a_refresh_broke_builds_it_again() {
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join("a.go"), "package a\n\nfunc A() {}\n").unwrap();
        let server = Server::with_config(Config {
            watch: false,
            ..Config::default()
        });
        assert_eq!(server.index_at_launch(tree.path().to_owned()).await, None);
        let root = tree.path().display().to_string();
        server.roots.current(&root).unwrap().poison();

        let answer = server
            .compact_answer(tree.path().to_owned(), |indexed| {
                indexed.engine.index().len().to_string()
            })
            .await;
        let listed = server.compact_index_stats(JsonObject::new()).await;

        assert_eq!(answer, Ok(format!("[repository {root}]\n1")));
        assert!(
            listed
                .as_ref()
                .is_ok_and(|line| line.starts_with(&format!("{root} (default): built, 1 file"))),
            "{listed:?}"
        );
    }
}
