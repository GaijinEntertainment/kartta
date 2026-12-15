//! `kartta-mcp [ROOT]`: serves the kartta tools over stdio until the client disconnects.
//!
//! A `ROOT` argument, or `KARTTA_ROOT` when there is none, starts indexing that repository at launch. stdout carries
//! protocol frames alone, and every diagnostic goes to stderr.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use kartta_mcp::{Config, Server};
use rmcp::ServiceExt;
use rmcp::transport::stdio;

const USAGE: &str = "usage: kartta-mcp [ROOT]

Serves the kartta code graph tools over MCP on stdio. ROOT, or KARTTA_ROOT when no ROOT is given, starts indexing
that repository at launch. A call of the compact set, the default, answers for the launch root, else the git
repository of the working directory, unless it names another repository, and builds that repository's index on first
use. Every tool of the explicit set names the root it asks about, which index_stats may leave out to list every root
held, and its index_root tool builds one.

Environment:
  KARTTA_ROOT            the repository to index at launch
  KARTTA_CACHE_DIR       a directory builds share per-file data through, so a build after the first reads what the
                         files it finds unchanged computed before; it costs disk, about 590 MiB for a 170k-file
                         checkout (default: kartta under the user's cache directory; empty: none)
  KARTTA_CACHE_ENTRY_TTL_SECS
                         the age in seconds past which a cache entry expires (unset, empty or 0: a week)
  KARTTA_GREP_INDEX      memory, file or mmap: where the trigram index that narrows grep lives; it costs a read of
                         every text file per build, and about 117 MiB of scratch for a 170k-file checkout
                         (default: mmap; empty: none, and grep reads every file)
  KARTTA_GREP_INDEX_DIR  where a file or mmap trigram index lives (default: the temporary directory)
  KARTTA_THREADS         how many threads builds and queries run on (default: every core)
  KARTTA_WATCH           off, 0, false or no: take in edits only through the explicit set's refresh tool (default:
                         follow the tree)
  KARTTA_MAX_ROOTS       how many roots the server holds an index of at once (default: 4)
  KARTTA_UPDATE_CHECK    off, 0, false or no: ask for no newer release (default: at most once a day per user cache
                         directory, an HTTPS GET of the latest release's tag from api.github.com through the system's
                         curl, which sends nothing about the user, the roots or their indexes; off when CI is set)
  KARTTA_TOOLS           compact or explicit: a few tools with plain-line answers that wait for a build, or one tool
                         per engine question, each naming its root but index_stats, which may leave it out, with tagged
                         answers (default: compact)";

enum Launch {
    Serve(Option<PathBuf>),
    Print(String),
}

fn launch(mut arguments: impl Iterator<Item = OsString>) -> Result<Launch, String> {
    let root = match arguments.next() {
        None => std::env::var_os("KARTTA_ROOT").filter(|root| !root.is_empty()),
        Some(flag) if flag == "-h" || flag == "--help" => {
            return Ok(Launch::Print(USAGE.to_owned()));
        }
        Some(flag) if flag == "-V" || flag == "--version" => {
            return Ok(Launch::Print(format!(
                "kartta-mcp {}",
                env!("CARGO_PKG_VERSION")
            )));
        }
        Some(flag) if flag.to_string_lossy().starts_with('-') => {
            return Err(format!(
                "unknown option {}\n\n{USAGE}",
                flag.to_string_lossy()
            ));
        }
        Some(root) => Some(root),
    };
    if let Some(extra) = arguments.next() {
        return Err(format!(
            "unexpected argument {}\n\n{USAGE}",
            extra.to_string_lossy()
        ));
    }
    Ok(Launch::Serve(root.map(PathBuf::from)))
}

#[expect(
    clippy::print_stderr,
    reason = "stdout carries protocol frames, so diagnostics go to stderr"
)]
fn warn(message: &str) {
    eprintln!("kartta-mcp: {message}");
}

async fn warn_unbuilt(root: String, launched: impl Future<Output = Option<String>>) {
    if let Some(error) = launched.await {
        warn(&format!(
            "the launch build of {root} ended without an index: {error}"
        ));
    }
}

#[expect(
    clippy::print_stdout,
    reason = "help and version are the answer to the command line, not a frame"
)]
fn print(text: &str) {
    println!("{text}");
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let root = match launch(std::env::args_os().skip(1)) {
        Ok(Launch::Serve(root)) => root,
        Ok(Launch::Print(text)) => {
            print(&text);
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            warn(&error);
            return ExitCode::from(2);
        }
    };
    let (config, warnings) = Config::from_env();
    for warning in &warnings {
        warn(warning);
    }

    let server = Server::with_config(config);
    if let Some(root) = root {
        let shown = root.display().to_string();
        tokio::spawn(warn_unbuilt(shown, server.index_at_launch(root)));
    } else if let Ok(dir) = std::env::current_dir() {
        server.work_in(&dir);
    }
    let service = match server.serve(stdio()).await {
        Ok(service) => service,
        Err(error) => {
            warn(&format!("the handshake failed: {error}"));
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = service.waiting().await {
        warn(&error.to_string());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::USAGE;

    #[test]
    fn the_help_lists_the_variables_the_readme_lists() {
        let readme: Vec<&str> = include_str!("../README.md")
            .lines()
            .filter_map(|line| line.strip_prefix("| `")?.split_once('`'))
            .map(|(name, _)| name)
            .collect();
        let help: Vec<&str> = USAGE
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .filter(|word| word.starts_with("KARTTA_"))
            .collect();

        assert_eq!(help, readme);
    }
}
