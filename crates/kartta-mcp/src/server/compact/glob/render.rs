//! The plain lines of the compact `glob`: a section per pattern, headed by the pattern as the call wrote it.

use kartta_fs::{EntryKind, Index};

use super::{Found, LISTED};
use crate::llmxml::line;
use crate::server::compact::counted;

/// How many bytes of records one section lists at most: past them it ends at an entry, and its last line counts what
/// it left out.
const SECTION_BYTES: usize = 6000;

/// Writes the section of `pattern` into `answer`: `== <pattern>`, then a path or an entry a line, and a last line that
/// counts what the section left out, or the line that says why the pattern found nothing.
pub(super) fn section(answer: &mut String, index: &Index, pattern: &str, found: &Found<'_>) {
    answer.push_str("== ");
    answer.push_str(&line(pattern));
    let mut section = Section {
        answer,
        records: 0,
        shown: 0,
    };
    let mut paths = index.paths();
    match found {
        Found::Globbed(capped) => {
            for &at in capped.items() {
                if !section.push(&line(paths.get(at))) {
                    break;
                }
            }
            section.end(capped.matched(), "paths, in path order", "no file matches");
        }
        Found::Dirs(shown, matched) => {
            for &at in shown {
                if !section.push(&format!("{}/", line(paths.get(at)))) {
                    break;
                }
            }
            section.end(
                *matched,
                "directories, in path order",
                "no directory matches",
            );
        }
        Found::Named(ranked) => {
            let items = ranked.items();
            for found in items {
                if !section.push(&line(paths.get(found.position))) {
                    break;
                }
            }
            section.end(
                ranked.matched().unwrap_or(items.len()),
                "matching paths, best first",
                "no file matches",
            );
        }
        Found::Listed(listing) => {
            for listed in listing.items() {
                let entry = listed.entry();
                let path = line(entry.path());
                let record = match (entry.kind(), entry.target(), listed.unlisted()) {
                    (EntryKind::Dir, _, Some(0)) => format!("{path}/ (empty)"),
                    (EntryKind::Dir, _, Some(below)) => {
                        format!("{path}/ ({})", counted(below, "entry", "entries"))
                    }
                    (EntryKind::Dir, _, None) => format!("{path}/"),
                    (_, Some(target), _) => format!("{path} -> {}", line(target)),
                    (_, None, _) => path.into_owned(),
                };
                if !section.push(&record) {
                    break;
                }
            }
            let shown = section.shown;
            if listing.is_empty() {
                section.say("the directory is empty");
            } else if listing.truncated() {
                section.say(&format!(
                    "({shown} of the first {} entries shown, more past the cap of {LISTED}; the directory holds {} at \
                     every depth - narrow it with a glob)",
                    listing.len(),
                    listing.total()
                ));
            } else if shown < listing.len() {
                section.say(&format!(
                    "({shown} of {} entries shown; the directory holds {} at every depth - narrow it with a glob)",
                    listing.len(),
                    listing.total()
                ));
            }
        }
        Found::Wrong(why) => section.say(why),
    }
}

/// A section as it is written into the answer: how many bytes of records it holds, and how many records it shows.
struct Section<'a> {
    answer: &'a mut String,
    records: usize,
    shown: usize,
}

impl Section<'_> {
    /// Appends `record`, written as an answer writes a record, on a line of its own, and whether it fit within
    /// [`SECTION_BYTES`]; one that does not fit is left out.
    fn push(&mut self, record: &str) -> bool {
        if self.records + 1 + record.len() > SECTION_BYTES {
            return false;
        }
        self.records += 1 + record.len();
        self.say(record);
        self.shown += 1;
        true
    }

    /// Appends `text`, a line the section says of itself, whatever its size.
    fn say(&mut self, text: &str) {
        self.answer.push('\n');
        self.answer.push_str(text);
    }

    /// Ends the section of a search that matched `total` paths, `what` naming them: a last line counts those it left
    /// out, and one that matched none says `none`.
    fn end(mut self, total: usize, what: &str, none: &str) {
        if total == 0 {
            self.say(none);
        } else if self.shown < total {
            let shown = self.shown;
            self.say(&format!("({shown} of {total} {what} - narrow the pattern)"));
        }
    }
}
