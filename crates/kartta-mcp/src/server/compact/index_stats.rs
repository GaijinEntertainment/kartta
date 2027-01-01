//! `index_stats` of the compact set: each repository the server holds, with the state of its index.

pub(super) mod render;

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kartta::Followed;
use rmcp::model::JsonObject;
use rmcp::{tool, tool_router};
use serde_json::json;

use super::{Arguments, ROOT_NAMES, counted, loaded_upfront, schema};
use crate::server::{Server, answer_from};
use crate::state::{Served, Unready};
use crate::update::Told;

#[tool_router(router = index_stats_router, vis = "pub(super)")]
impl Server {
    #[tool(
        name = "index_stats",
        description = "Show index and watch status, files and symbols. Pass root and refresh: true to rescan one \
                       repository when the watch is off or missed edits.",
        input_schema = schema(vec![("refresh", json!({"type": "boolean"}))]),
        annotations(read_only_hint = true),
        meta = loaded_upfront()
    )]
    async fn compact_index_stats(&self, arguments: JsonObject) -> Result<String, String> {
        let launch = self.launch.get().map(PathBuf::as_path);
        let refresh = arguments
            .get("refresh")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        let Some(root) = Arguments(arguments).string(&ROOT_NAMES) else {
            if refresh {
                return Ok(
                    "to refresh, pass root, the absolute path of one indexed repository".to_owned(),
                );
            }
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
            Ok(served) if refresh => self.refreshed_lines(served, launch).await,
            held => Ok(self.held_lines(held, launch).await),
        }
    }
}

impl Server {
    async fn refreshed_lines(
        &self,
        served: Arc<Served>,
        launch: Option<&Path>,
    ) -> Result<String, String> {
        let index = Arc::clone(&served);
        let refreshed = tokio::task::spawn_blocking(move || {
            index
                .refresh(std::iter::empty())
                .map(|done| done.refresh.errors().count())
        })
        .await;
        let errors = match refreshed {
            _ if served.token().is_cancelled() => {
                return Ok(format!(
                    "{}: the server dropped this index during the refresh - query it again to rebuild it",
                    served.root().display()
                ));
            }
            Ok(Ok(errors)) => errors,
            Ok(Err(error)) if served.is_broken() => return Ok(render::broken(&served, &error)),
            Ok(Err(error)) => return Ok(error),
            Err(error) => return Err(format!("the refresh stopped before it answered: {error}")),
        };
        let mut lines = self.held_lines(Ok(served), launch).await;
        let _ = write!(lines, "\nrefreshed, {}", counted(errors, "error", "errors"));
        Ok(lines)
    }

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

        assert!(
            answer
                .as_ref()
                .is_ok_and(|answer| answer.starts_with(&format!("[repository {root}]\n1\n"))),
            "{answer:?}"
        );
        assert!(
            listed
                .as_ref()
                .is_ok_and(|line| line.starts_with(&format!("{root} (default): built, 1 file"))),
            "{listed:?}"
        );
    }
}
