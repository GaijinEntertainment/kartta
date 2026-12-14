//! The plain lines of the compact `index_stats`.

use std::fmt::Write;
use std::path::Path;
use std::time::Duration;

use crate::server::compact::counted;
use crate::state::{Dropped, Indexed, Progress, Served, Unready};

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
        "{}: built, {}, {watch}",
        named(&indexed.root, default),
        counted(indexed.files(), "file", "files")
    );
    let graphs = indexed.graphs();
    if graphs.is_empty() {
        lines.push_str("\n  no file of a language the code graph reads");
    }
    for row in graphs {
        let _ = write!(
            lines,
            "\n  {}: {}, {}",
            row.family,
            counted(row.files, "file", "files"),
            counted(row.symbols, "symbol", "symbols")
        );
        if row.unheld > 0 {
            let _ = write!(
                lines,
                ", {} left out",
                counted(
                    row.unheld,
                    "binary or unreadable file",
                    "binary or unreadable files"
                )
            );
        }
    }
    lines
}

/// What a root holds in place of an index: a build under way, or the failure of its last build.
pub(in crate::server::compact) fn unready(unready: &Unready, launch: Option<&Path>) -> String {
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

/// What a call answers once it waited `waited` for the build of a root: the root's line, and that the build goes on
/// while it still builds.
pub(in crate::server::compact) fn waited(
    unready: &Unready,
    launch: Option<&Path>,
    waited: Duration,
) -> String {
    let line = self::unready(unready, launch);
    if !matches!(unready, Unready::Building { .. }) {
        return line;
    }
    format!(
        "{line}\nthis call waited {} s for the build, which goes on - call again to wait for it",
        waited.as_secs()
    )
}

/// The root a call's build dropped to stay within the bound on roots, and why the bound chose it.
pub(in crate::server::compact) fn dropped(dropped: &Dropped) -> String {
    let Dropped { path, why, bound } = dropped;
    format!(
        "this call dropped {path:?} to stay within KARTTA_MAX_ROOTS={bound} roots, {why} - a call that names it \
         indexes it again"
    )
}

/// A held root whose index could not answer: that a refresh broke it, and that a call builds it again, when one did,
/// else the `error` it answered.
pub(in crate::server::compact) fn broken(served: &Served, error: &str) -> String {
    let error = if served.is_broken() {
        "a refresh panicked partway, so the index may hold half of it - a call that names it builds it again"
    } else {
        error
    };
    format!("{}: broken: {error}", served.root().display())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_that_ends_on_a_failed_build_answers_its_failure_alone() {
        let failed = Unready::Failed {
            root: "/r".to_owned(),
            error: "no such directory".to_owned(),
        };

        let answer = waited(&failed, None, Duration::from_mins(15));

        assert_eq!(
            answer,
            "/r: failed: no such directory - a call that names it builds it again"
        );
    }
}
