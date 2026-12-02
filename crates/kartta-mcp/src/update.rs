//! Whether kartta has released a newer `kartta-mcp` than the running one, asked of the release source at most once a
//! day by the servers that share a user cache directory.

use std::fs::OpenOptions;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use serde::Deserialize;

/// Where the latest release is asked for: GitHub's answer for the repository's most recent published release.
pub(crate) const SOURCE: &str =
    "https://api.github.com/repos/GaijinEntertainment/kartta/releases/latest";

/// The page of the release whose tag follows.
const RELEASE_PAGE: &str = "https://github.com/GaijinEntertainment/kartta/releases/tag/";

/// What `kept` holds after a failed request when it held no tag. Anything else that is not a tag, an empty file or a
/// cut write, reads as no answer, so the next server asks again.
const UNANSWERED: &str = "none";

/// How long a kept answer stands in for a request.
const KEPT_FOR: Duration = Duration::from_hours(24);

/// How many seconds a request may take before it gives up, as curl's `--max-time` reads it.
const REQUEST_SECS: &str = "5";

/// The notice of a newer release, once one is known, and which answers carried it.
#[derive(Debug, Default)]
pub(crate) struct Notice {
    text: OnceLock<String>,
    index_root: AtomicBool,
    roots: AtomicBool,
}

/// An answer that carries the notice once per process.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Told {
    /// An `index_root` answer.
    IndexRoot,
    /// An `index_stats` answer that names no root.
    Roots,
}

impl Notice {
    /// The notice, when a newer release is known and no `told` answer carried it before.
    pub(crate) fn once(&self, told: Told) -> Option<&str> {
        let text = self.text.get()?;
        let carried = match told {
            Told::IndexRoot => &self.index_root,
            Told::Roots => &self.roots,
        };
        (!carried.swap(true, Ordering::Relaxed)).then_some(text.as_str())
    }
}

/// Starts a thread that learns the latest release, from the file `kept` when it was written within the day, else from
/// `source`, and when that release is newer than this server sets `notice` and writes it on stderr. Every failure ends
/// the thread with no notice.
pub(crate) fn start(source: String, kept: PathBuf, notice: Arc<Notice>) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("kartta-update-check".to_owned())
        .spawn(move || {
            let latest = latest(&source, &kept, SystemTime::now());
            if let Some(text) = latest.and_then(|tag| newer(&tag, env!("CARGO_PKG_VERSION"))) {
                tell(&text);
                let _ = notice.text.set(text);
            }
        })
        .ok()
}

/// The tag of the latest release: the one `kept` holds when it was written less than a day before `now`, else the one
/// `source` answers. The read, the request and the record of its answer, or of its failure, happen under a lock on
/// `kept`, so of the servers that share `kept` and start within a day, however close together, one makes the request
/// and every other reads what it answered.
fn latest(source: &str, kept: &Path, now: SystemTime) -> Option<String> {
    std::fs::create_dir_all(kept.parent()?).ok()?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(kept)
        .ok()?;
    file.lock().ok()?;
    let mut held = String::new();
    #[expect(
        clippy::verbose_file_reads,
        reason = "the read goes through the locked handle: Windows refuses a read of a locked file through another"
    )]
    let read = file.read_to_string(&mut held);
    read.ok()?;
    let written = file
        .metadata()
        .and_then(|metadata| metadata.modified())
        .ok()?;
    let readable = held == UNANSWERED || version(&held).is_some();
    if readable
        && now
            .duration_since(written)
            .map_or(true, |age| age < KEPT_FOR)
    {
        return Some(held);
    }
    let tag = request(source);
    let answer = match &tag {
        Some(tag) => tag,
        None if readable => &held,
        None => UNANSWERED,
    };
    let _ = file
        .set_len(0)
        .and_then(|()| file.rewind())
        .and_then(|()| file.write_all(answer.as_bytes()));
    tag
}

/// The latest release's tag as `source` answers it, through the system's `curl`.
fn request(source: &str) -> Option<String> {
    let answer = Command::new("curl")
        .args([
            "--silent",
            "--fail",
            "--max-time",
            REQUEST_SECS,
            "--header",
            "Accept: application/vnd.github+json",
            source,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !answer.status.success() {
        return None;
    }
    let release: Release = serde_json::from_slice(&answer.stdout).ok()?;
    version(&release.tag_name)?;
    Some(release.tag_name)
}

/// The one field of GitHub's release answer the check reads.
#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

/// The notice of the release `tag`, when it is newer than the `running` version.
fn newer(tag: &str, running: &str) -> Option<String> {
    (version(tag)? > version(running)?).then(|| {
        let latest = tag.strip_prefix('v').unwrap_or(tag);
        format!(
            "kartta-mcp {latest} is released, and this server runs {running} - news for the user, not a step for this \
             session: {RELEASE_PAGE}{tag}"
        )
    })
}

/// The major, minor and patch numbers of `tag`, a `v` before them or none, or `None` when it holds anything else.
fn version(tag: &str) -> Option<[u64; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut version = [0; 3];
    for number in &mut version {
        let digits = parts
            .next()
            .filter(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))?;
        *number = digits.parse().ok()?;
    }
    parts.next().is_none().then_some(version)
}

#[expect(
    clippy::print_stderr,
    reason = "stdout carries protocol frames, so the notice's line for whoever reads the server's log goes to stderr"
)]
fn tell(text: &str) {
    eprintln!("{text}");
}

/// Release sources on the loopback interface, for tests: no test opens a connection off the machine.
#[cfg(test)]
pub(crate) mod stand_in {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A release source that answers every request with one tag, and counts the requests.
    pub(crate) struct Source {
        pub(crate) url: String,
        asked: Arc<AtomicUsize>,
    }

    impl Source {
        /// How many requests reached the source.
        pub(crate) fn asked(&self) -> usize {
            self.asked.load(Ordering::SeqCst)
        }
    }

    /// The URL a request to `listener` asks.
    pub(crate) fn url(listener: &TcpListener) -> String {
        format!(
            "http://{}/repos/GaijinEntertainment/kartta/releases/latest",
            listener.local_addr().unwrap()
        )
    }

    /// A source that answers `tag` as the latest release's, as GitHub's release answer names it.
    pub(crate) fn answering(tag: &str) -> Source {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = url(&listener);
        let asked = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&asked);
        let body = format!("{{\"url\":\"x\",\"tag_name\":\"{tag}\",\"draft\":false}}");
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counted.fetch_add(1, Ordering::SeqCst);
                answer(stream, &body);
            }
        });
        Source { url, asked }
    }

    /// Reads one request from `stream` to the blank line that ends its head, and answers `body` as JSON.
    fn answer(mut stream: TcpStream, body: &str) {
        let mut request = BufReader::new(&stream);
        let mut line = String::new();
        while request.read_line(&mut line).is_ok_and(|read| read > 2) {
            line.clear();
        }
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_reads_as_three_numbers_with_or_without_its_v() {
        assert_eq!(version("v0.12.3"), Some([0, 12, 3]));
        assert_eq!(version("1.0.0"), Some([1, 0, 0]));
        for unread in [
            "",
            "v1.0",
            "v1.0.0.0",
            "v1.0.0-rc1",
            "v+1.0.0",
            "v1..0",
            "kartta-v1.0.0",
            "v1.0.x",
        ] {
            assert_eq!(version(unread), None, "{unread:?}");
        }
    }

    #[test]
    fn only_a_newer_release_makes_a_notice() {
        assert_eq!(
            newer("v0.10.0", "0.9.3").as_deref(),
            Some(
                "kartta-mcp 0.10.0 is released, and this server runs 0.9.3 - news for the user, not a step for this \
                 session: https://github.com/GaijinEntertainment/kartta/releases/tag/v0.10.0"
            )
        );
        for (tag, running) in [
            ("v0.9.3", "0.9.3"),
            ("v0.9.2", "0.9.3"),
            ("v1.0.0-rc1", "0.9.3"),
            ("v1.0.0", "0.9.3-dev"),
        ] {
            assert_eq!(newer(tag, running), None, "{tag} against {running}");
        }
    }

    #[test]
    fn a_source_answer_is_kept_and_read_within_the_day() {
        let source = stand_in::answering("v2.0.0");
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("cache").join("latest-release");
        let now = SystemTime::now();

        let first = latest(&source.url, &kept, now);
        let within = latest(&source.url, &kept, now + KEPT_FOR - Duration::from_secs(1));
        let after = latest(&source.url, &kept, now + KEPT_FOR + Duration::from_secs(1));

        assert_eq!(
            [first, within, after],
            [
                Some("v2.0.0".to_owned()),
                Some("v2.0.0".to_owned()),
                Some("v2.0.0".to_owned())
            ]
        );
        assert_eq!(
            source.asked(),
            2,
            "the day's second read asks nothing, the next day's asks again"
        );
    }

    #[test]
    fn a_failed_request_still_counts_as_the_day_s_one() {
        let refused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = stand_in::url(&refused);
        drop(refused);
        let source = stand_in::answering("v2.0.0");
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("latest-release");
        let now = SystemTime::now();

        let failed = latest(&url, &kept, now);
        let within = latest(&source.url, &kept, now);

        assert_eq!([failed, within], [None, Some(UNANSWERED.to_owned())]);
        assert_eq!(source.asked(), 0);
    }

    #[test]
    fn a_kept_answer_that_is_not_a_tag_is_asked_again() {
        let source = stand_in::answering("v2.0.0");
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("latest-release");
        std::fs::write(&kept, "v2.").unwrap();

        assert_eq!(
            latest(&source.url, &kept, SystemTime::now()).as_deref(),
            Some("v2.0.0")
        );
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "v2.0.0");
        assert_eq!(source.asked(), 1);
    }

    #[test]
    fn of_checks_started_together_one_asks_the_source() {
        let source = stand_in::answering("v2.0.0");
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("latest-release");
        let now = SystemTime::now();

        let tags: Vec<Option<String>> = std::thread::scope(|scope| {
            let mut checks = Vec::new();
            for _ in 0..8 {
                checks.push(scope.spawn(|| latest(&source.url, &kept, now)));
            }
            checks
                .into_iter()
                .map(|check| check.join().unwrap())
                .collect()
        });

        assert_eq!(source.asked(), 1);
        assert_eq!(
            tags,
            vec![Some("v2.0.0".to_owned()); 8],
            "each learns what the one request answered"
        );
    }

    #[test]
    fn a_check_that_cannot_keep_its_answer_asks_nothing() {
        let source = stand_in::answering("v2.0.0");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();

        assert_eq!(
            latest(&source.url, &file.join("latest-release"), SystemTime::now()),
            None
        );
        assert_eq!(source.asked(), 0);
    }

    #[test]
    fn an_answer_that_names_no_release_tag_is_none() {
        let source = stand_in::answering("latest");
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            latest(
                &source.url,
                &dir.path().join("latest-release"),
                SystemTime::now()
            ),
            None
        );
        assert_eq!(source.asked(), 1);
    }
}
