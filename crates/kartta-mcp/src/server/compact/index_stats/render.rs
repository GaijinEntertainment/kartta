//! The plain lines of the compact `index_stats`.

use std::fmt::Write;
use std::path::Path;

use crate::state::{Indexed, Progress, Unready};

/// The answer of a server that holds no repository.
pub(super) const NOTHING_HELD: &str =
    "no repository is indexed - a call indexes the repository it answers for on first use";

/// A built index: its root, how many files it holds and whether it follows the tree, then a line per language
/// family with its files and symbols, and the files it claims and holds no record of, binary or unreadable ones.
/// `default` marks the launch root.
pub(super) fn built(indexed: &Indexed, default: bool) -> String {
    let watch = indexed.watch.off.as_ref().map_or_else(
        || "watch on".to_owned(),
        |reason| format!("watch off: {reason}"),
    );
    let mut lines = format!(
        "{}: built, {} files, {watch}",
        named(&indexed.root, default),
        indexed.files()
    );
    let graphs = indexed.graphs();
    if graphs.is_empty() {
        lines.push_str("\n  no file of a language the code graph reads");
    }
    for row in graphs {
        let _ = write!(
            lines,
            "\n  {}: {} files, {} symbols",
            row.family, row.files, row.symbols
        );
        if row.unheld > 0 {
            let _ = write!(
                lines,
                ", {} binary or unreadable files left out",
                row.unheld
            );
        }
    }
    lines
}

/// What a root holds in place of an index: a build under way, or the failure of its last build.
pub(super) fn unready(unready: &Unready, launch: Option<&Path>) -> String {
    match unready {
        Unready::Building {
            root,
            elapsed,
            progress,
        } => {
            let standing = match progress {
                Progress::Runs => String::new(),
                Progress::Waits(Some(behind)) => {
                    format!(", waiting for the build of {behind} to end")
                }
                Progress::Waits(None) => ", not started yet".to_owned(),
            };
            format!(
                "{}: building{standing}, {} s so far",
                named(root, is_launch(root, launch)),
                elapsed.as_secs()
            )
        }
        Unready::Failed { root, error } => format!(
            "{}: failed: {error} - a call that names it builds it again",
            named(root, is_launch(root, launch))
        ),
        Unready::Unheld(miss) => miss.clone(),
    }
}

/// A held root whose index could not answer, with the `error` it answered.
pub(super) fn broken(root: &Path, error: &str) -> String {
    format!("{}: broken: {error}", root.display())
}

/// A root the server holds no index of.
pub(super) fn unheld(root: &str) -> String {
    format!("{root}: not indexed - a call that names a path in it, or root, indexes it")
}

/// A `root` that is not an absolute path.
pub(super) fn relative(root: &str) -> String {
    format!(
        "root {root:?} is not an absolute path - pass a repository's absolute path, or leave root out to list every \
         repository held"
    )
}

/// `root`, marked as the default when it is the launch root.
fn named(root: &str, default: bool) -> String {
    if default {
        format!("{root} (default)")
    } else {
        root.to_owned()
    }
}

fn is_launch(root: &str, launch: Option<&Path>) -> bool {
    launch == Some(Path::new(root))
}
