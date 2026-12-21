//! The plain lines of the compact `grep`: a section per pattern, headed by the pattern and the lines and files it
//! matched, then each matched file's path once with its lines under their numbers, the path alone where the files are
//! listed alone, and a count of what the limit or the answer's size left out.

use std::cell::OnceCell;
use std::fmt::Write;

use kartta::Engine;
use kartta_fs::{Index, Line, LineKind, Matches, Narrowing};

use super::Found;
use crate::llmxml::line;
use crate::server::GREP_LINE_BYTES;
use crate::server::compact::{counted, line_cut_line};

/// How many bytes an answer holds before each section is cut to its share of them. `KARTTA_COMPACT_GREP_BUDGET`
/// replaces it, an experiment's setting.
pub(super) const BUDGET: usize = 5000;

/// The fewest bytes the answer's budget holds, as `KARTTA_COMPACT_GREP_BUDGET` sets it.
pub(super) const FLOOR: usize = 600;

/// How many matching lines each file of a cut section shows.
const HITS: usize = 6;

/// How many bytes of a pattern its section's header shows.
const PATTERN_BYTES: usize = 200;

/// What follows the path of a file a graph holds that no longer has the size the index read.
const CHANGED: &str = " (changed since indexed)";

/// The line that ends an answer showing a file marked [`CHANGED`], outside the budget.
const CHANGED_LINE: &str = "a file marked (changed since indexed) no longer has the size the index read, so a \
                            definition named over its lines may not hold them now; index_stats with root and refresh: \
                            true reads it again";

/// How a call asks its sections to be shown.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shape {
    /// The context lines a side of each hit.
    pub(super) context: usize,
    /// The most matching lines a pattern lists, or files where it lists the files alone.
    pub(super) limit: usize,
    /// How many bytes the answer holds before its sections are cut.
    pub(super) budget: usize,
    /// Whether a section lists the matched files alone.
    pub(super) files_only: bool,
}

/// The answer of the sections `found`, each pattern with what it found, a blank line between them, a line that counts
/// the files no search read, and `last`: each section in full when they all fit [`Shape::budget`], and else each cut to
/// its share of what the two closing lines leave of the budget, as [`shares`] deals them. An answer that shows a cut
/// line ends with the line that names what shows the rest of it, and one that shows a file marked [`CHANGED`] with
/// [`CHANGED_LINE`], both outside the budget.
pub(super) fn answer(
    engine: &Engine,
    found: &[(&str, Found<'_>)],
    shape: &Shape,
    last: &str,
) -> String {
    let sections: Vec<Section<'_>> = found
        .iter()
        .map(|(pattern, found)| Section::of(engine, pattern, found, shape))
        .collect();
    let full: Vec<Option<(String, Shows)>> = sections
        .iter()
        .map(|section| section.full(shape.budget))
        .collect();
    let mut unread = unread(found);
    unread.push_str(last);
    let sizes: Vec<usize> = (full.iter())
        .map(|text| {
            text.as_ref().map_or_else(
                || shape.budget.saturating_add(1),
                |(text, _)| text.len() + 2,
            )
        })
        .collect();
    let written: Vec<(String, Shows)> = if full.iter().all(Option::is_some)
        && sizes.iter().sum::<usize>() + unread.len() <= shape.budget
    {
        full.into_iter().flatten().collect()
    } else {
        drop(full);
        let shares = shares(&sizes, shape.budget.saturating_sub(unread.len()));
        (sections.iter().zip(shares))
            .map(|(section, share)| section.render(share.saturating_sub(2)))
            .collect()
    };
    let mut answer = String::new();
    let mut shows = Shows::default();
    for (text, shown) in &written {
        if !answer.is_empty() {
            answer.push_str("\n\n");
        }
        answer.push_str(text);
        shows.cut |= shown.cut;
        shows.changed |= shown.changed;
    }
    answer.push_str(&unread);
    if shows.cut {
        answer.push_str("\n\n");
        answer.push_str(&line_cut_line(GREP_LINE_BYTES));
    }
    if shows.changed {
        answer.push_str("\n\n");
        answer.push_str(CHANGED_LINE);
    }
    answer
}

/// What a written section shows that a line closing the answer explains: a cut line, and a file marked [`CHANGED`].
#[derive(Debug, Clone, Copy, Default)]
struct Shows {
    cut: bool,
    changed: bool,
}

/// The share of `budget` each section of full size `sizes` gets: a section that needs less than an even split of what
/// is left takes its full size, and the larger sections split the rest evenly, so the shares never pass `budget`.
fn shares(sizes: &[usize], budget: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&at| sizes[at]);
    let mut shares = vec![0; sizes.len()];
    let mut left = budget;
    for (dealt, &at) in order.iter().enumerate() {
        let even = left / (sizes.len() - dealt);
        shares[at] = sizes[at].min(even);
        left = left.saturating_sub(shares[at]);
    }
    shares
}

/// A blank line and the line that counts the files a search did not read: binary files, symlinks, files over 4 MiB,
/// files that would not read and those a cancellation left, each the most any pattern's search left; empty when every
/// search read every file it selected.
fn unread(found: &[(&str, Found<'_>)]) -> String {
    let searches = found.iter().filter_map(|(_, found)| match found {
        Found::Matched(matches) | Found::Unquoted(matches) => Some(matches),
        Found::Wrong(_) => None,
    });
    let mut most = [0_usize; 5];
    for matches in searches {
        let cancelled = if matches.cancelled() {
            matches.unsearched()
        } else {
            0
        };
        let counts = [
            matches.binary(),
            matches.symlinks(),
            matches.oversized(),
            matches.failures().len(),
            cancelled,
        ];
        for (most, count) in most.iter_mut().zip(counts) {
            *most = (*most).max(count);
        }
    }
    let [binary, symlinks, oversized, unreadable, cancelled] = most;
    let named: Vec<String> = [
        (binary, format!("{binary} binary")),
        (symlinks, counted(symlinks, "symlink", "symlinks")),
        (oversized, format!("{oversized} over 4 MiB")),
        (unreadable, format!("{unreadable} unreadable")),
        (cancelled, format!("{cancelled} left by a cancelled search")),
    ]
    .into_iter()
    .filter(|&(count, _)| count > 0)
    .map(|(_, named)| named)
    .collect();
    if named.is_empty() {
        return String::new();
    }
    format!("\n\n(files not read: {})", named.join(", "))
}

/// One pattern's section, before it is written in full or cut to a share.
struct Section<'a> {
    /// The engine whose graphs name the definitions that hold each run of matches.
    engine: &'a Engine,
    header: String,
    files: Vec<File<'a>>,
    /// The lines that end the section: why its pattern asked nothing, or what the limit left unsearched.
    footers: Vec<String>,
    context: usize,
    files_only: bool,
}

/// One matched file of a section.
struct File<'a> {
    path: String,
    lines: &'a [Line],
    /// How many of `lines` matched.
    hits: usize,
    /// The definitions that hold its runs of matches, looked up when the file is first written.
    holders: OnceCell<Holders>,
}

/// Each match line of a file that heads a run of matches one definition holds, with the line that names it, and
/// whether a graph holds the file and it no longer has the size the index read, so those definitions may have moved.
/// An edit that keeps the size goes unseen.
#[derive(Debug, Default)]
struct Holders {
    records: Vec<(u64, String)>,
    changed: bool,
}

impl<'a> Section<'a> {
    fn of(engine: &'a Engine, pattern: &str, found: &'a Found<'_>, shape: &Shape) -> Self {
        let mut section = Self {
            engine,
            header: format!("== {}", shown(pattern)),
            files: Vec::new(),
            footers: Vec::new(),
            context: shape.context,
            files_only: shape.files_only,
        };
        let (matches, unquoted) = match found {
            Found::Matched(matches) => (matches, false),
            Found::Unquoted(matches) => (matches, true),
            Found::Wrong(why) => {
                section.footers.push(why.clone());
                return section;
            }
        };
        if unquoted {
            section.header.push_str(", matched without its quotes");
        }
        if matches.lines() == 0 {
            section.header.push_str(&no_match(pattern));
            return section;
        }
        section.header.push_str(&counts(matches, shape.files_only));
        let mut paths = engine.index().paths();
        for file in matches.files() {
            let path = paths.get(file.position()).to_owned();
            let hits = (file.lines().iter())
                .filter(|line| line.kind() == LineKind::Match)
                .count();
            section.files.push(File {
                path,
                lines: file.lines(),
                hits,
                holders: OnceCell::new(),
            });
        }
        section.footers.extend(footers(matches, shape));
        section
    }

    /// The section written in full, and what it shows that a closing line explains, or `None` where it passes `most`
    /// bytes: each file's lines are counted before the file is written, so no more than `most` bytes are written to
    /// learn that the section needs a cut.
    fn full(&self, most: usize) -> Option<(String, Shows)> {
        let mut text = self.header.clone();
        let mut shows = Shows::default();
        for (at, file) in self.files.iter().enumerate() {
            let least: usize = if self.files_only {
                0
            } else {
                (file.lines.iter())
                    .map(|listed| listed.text().len() + 2)
                    .sum()
            };
            if text.len() + least > most {
                return None;
            }
            text.push_str(if self.files_only || at == 0 {
                "\n"
            } else {
                "\n\n"
            });
            let (block, shows_cut) = self.block(file, None, usize::MAX);
            text.push_str(&block);
            shows.cut |= shows_cut;
            shows.changed |= file.changed();
        }
        for footer in &self.footers {
            text.push('\n');
            text.push_str(footer);
        }
        (text.len() <= most).then_some((text, shows))
    }

    /// The section cut to `share` bytes: a file shows [`HITS`] matching lines at most, the first file fewer where they
    /// do not fit, or its path alone where the files are listed alone, files are written in path order while they fit
    /// with room left to name the rest, the first always, and a last line names the files left out, with their counts
    /// unless the files are listed alone, as far as the share allows; with what it shows that a closing line explains.
    fn render(&self, share: usize) -> (String, Shows) {
        let mut text = self.header.clone();
        let mut shows = Shows::default();
        let fixed: usize = text.len()
            + self
                .footers
                .iter()
                .map(|footer| footer.len() + 1)
                .sum::<usize>();
        let entries: Vec<usize> = (self.files.iter())
            .map(|file| line(&file.path).len() + digits(file.hits) + 3)
            .collect();
        let mut naming: usize = entries.iter().map(|entry| entry + 2).sum();
        let mut used = fixed;
        let mut left: Vec<usize> = Vec::new();
        for (at, file) in self.files.iter().enumerate() {
            naming -= entries[at] + 2;
            let room = naming.min(share / 4);
            let fits = if at == 0 {
                share.saturating_sub(used + room)
            } else {
                usize::MAX
            };
            let (block, shows_cut) = self.block(file, Some(HITS), fits);
            if at > 0 && used + block.len() + 2 + room > share {
                left = (at..self.files.len()).collect();
                break;
            }
            text.push_str(if self.files_only || at == 0 {
                "\n"
            } else {
                "\n\n"
            });
            text.push_str(&block);
            shows.cut |= shows_cut;
            shows.changed |= file.changed();
            used += block.len() + 2;
        }
        if !left.is_empty() {
            text.push('\n');
            text.push_str(&also_in(
                &self.files,
                &left,
                share.saturating_sub(used),
                self.files_only,
            ));
        }
        for footer in &self.footers {
            text.push('\n');
            text.push_str(footer);
        }
        (text, shows)
    }

    /// `file` as the section writes it: its path, and for the lines of a content section each line under its number,
    /// the definitions that hold them and `--` between runs that do not touch, its first `hits` matching lines alone
    /// where `hits` is set, with a line that counts the rest, and fewer matching lines, then fewer context lines, where
    /// the block passes `room` bytes; with whether it shows a cut line.
    fn block(&self, file: &File<'_>, hits: Option<usize>, room: usize) -> (String, bool) {
        if self.files_only {
            return (line(&file.path).into_owned(), false);
        }
        let holders = file
            .holders
            .get_or_init(|| holders(self.engine, &file.path, file.lines));
        let Some(most) = hits else {
            return file.render(file.hits, self.context, holders);
        };
        let mut shown = most.min(file.hits);
        let (mut block, mut cut) = file.render(shown, self.context, holders);
        while shown > 1 && block.len() > room {
            shown -= 1;
            (block, cut) = file.render(shown, self.context, holders);
        }
        let mut context = self.context;
        while context > 0 && block.len() > room {
            context -= 1;
            (block, cut) = file.render(shown, context, holders);
        }
        (block, cut)
    }
}

impl File<'_> {
    /// Whether the file is marked [`CHANGED`] where it is written.
    fn changed(&self) -> bool {
        self.holders.get().is_some_and(|holders| holders.changed)
    }

    /// The path of the file, marked [`CHANGED`] as `holders` says, and its lines up to its `shown`th matching line,
    /// each context line within `context` lines of a match, the runs headed as `holders` names them, with a line that
    /// counts the matching lines past it; with whether one of those lines is cut.
    fn render(&self, shown: usize, context: usize, holders: &Holders) -> (String, bool) {
        let mut block = line(&self.path).into_owned();
        if holders.changed {
            block.push_str(CHANGED);
        }
        let mut cut = false;
        let kept = within(kept(self.lines, shown, context), context);
        let mut holders = holders.records.iter().peekable();
        let mut previous: Option<u64> = None;
        for (at, listed) in kept.iter().enumerate() {
            let number = listed.number();
            let starts_run = previous.is_none_or(|previous| number > previous + 1);
            if starts_run && previous.is_some() && context > 0 {
                block.push_str("\n--");
            }
            let run_hit = starts_run.then(|| first_hit(&kept[at..])).flatten();
            let heads = run_hit.or_else(|| (listed.kind() == LineKind::Match).then_some(number));
            if let Some(hit) = heads
                && let Some((_, record)) = holders.next_if(|(at, _)| *at == hit)
            {
                block.push('\n');
                block.push_str(record);
            }
            block.push('\n');
            push_line(&mut block, listed);
            cut |= listed.cut().is_some();
            previous = Some(number);
        }
        if shown < self.hits {
            let _ = write!(block, "\n(+{} more matching lines)", self.hits - shown);
        }
        (block, cut)
    }
}

/// How many decimal digits `count` takes.
fn digits(count: usize) -> usize {
    count.checked_ilog10().map_or(1, |log| log as usize + 1)
}

/// The number of the first matching line of the run of touching lines `lines` opens.
fn first_hit(lines: &[&Line]) -> Option<u64> {
    let mut previous: Option<u64> = None;
    lines
        .iter()
        .take_while(|listed| {
            let touches = previous.is_none_or(|previous| listed.number() == previous + 1);
            previous = Some(listed.number());
            touches
        })
        .find(|listed| listed.kind() == LineKind::Match)
        .map(|listed| listed.number())
}

/// The matching lines of `lines` and their context lines within `context` lines of one of them.
fn within(lines: &[Line], context: usize) -> Vec<&Line> {
    let reach = u64::try_from(context).unwrap_or(u64::MAX);
    let matched: Vec<u64> = (lines.iter())
        .filter(|listed| listed.kind() == LineKind::Match)
        .map(Line::number)
        .collect();
    (lines.iter())
        .filter(|listed| {
            let number = listed.number();
            let next = matched.partition_point(|&at| at < number);
            let after = matched.get(next).is_some_and(|&at| at - number <= reach);
            let before = next
                .checked_sub(1)
                .is_some_and(|previous| number - matched[previous] <= reach);
            after || before
        })
        .collect()
}

/// The lines of `lines` up to the context after its `shown`th matching line.
fn kept(lines: &[Line], shown: usize, context: usize) -> &[Line] {
    let mut seen = 0;
    let Some(last) = lines.iter().position(|listed| {
        seen += usize::from(listed.kind() == LineKind::Match);
        listed.kind() == LineKind::Match && seen == shown
    }) else {
        return lines;
    };
    let reach = lines[last]
        .number()
        .saturating_add(u64::try_from(context).unwrap_or(u64::MAX));
    let end = lines[last + 1..]
        .iter()
        .position(|listed| listed.kind() == LineKind::Match || listed.number() > reach)
        .map_or(lines.len(), |offset| last + 1 + offset);
    &lines[..end]
}

/// Appends `listed`: `12:text` for a match, `11-text` for context, and the bytes a long line lost on each side.
fn push_line(block: &mut String, listed: &Line) {
    let separator = match listed.kind() {
        LineKind::Match => ':',
        LineKind::Context => '-',
    };
    let _ = write!(block, "{}{separator}", listed.number());
    let (before, after) = listed.cut().map_or((0, 0), |cut| (cut.before, cut.after));
    if before > 0 {
        let _ = write!(block, "[... omitted {before} bytes] ");
    }
    block.push_str(listed.text());
    if after > 0 {
        let _ = write!(block, " [... omitted {after} bytes]");
    }
}

/// The match lines of `lines`, the lines of the file at `path`, that head a run of matches one definition holds, each
/// with the line that names it: the first match a definition holds, and each where the definition holding it differs
/// from the previous match's, `in no named definition` where none does after one did. A match on the line its
/// definition starts on shows that definition itself and heads nothing. None where no graph holds the file, and only
/// where one does a stat of the file, to learn whether it changed since indexed.
fn holders(engine: &Engine, path: &str, lines: &[Line]) -> Holders {
    let Some(mut enclosing) = (engine.graph_of(path)).and_then(|(_, graph)| graph.enclosing(path))
    else {
        return Holders::default();
    };
    let mut records = Vec::new();
    let mut previous = None;
    for listed in lines
        .iter()
        .filter(|listed| listed.kind() == LineKind::Match)
    {
        let holder = u32::try_from(listed.number())
            .ok()
            .and_then(|number| enclosing.at(number))
            .map(|definition| {
                (
                    definition.qualified_name,
                    definition.line,
                    definition.end_line,
                )
            });
        if previous == Some(holder) {
            continue;
        }
        let opened = holder.is_some_and(|(_, start, _)| u64::from(start) == listed.number());
        let record = match holder {
            _ if opened => None,
            Some((name, start, end)) if end > start => Some(format!("in {name} ({start}-{end})")),
            Some((name, start, _)) => Some(format!("in {name} ({start})")),
            None if previous.is_some() => Some("in no named definition".to_owned()),
            None => None,
        };
        if let Some(record) = record {
            records.push((listed.number(), record));
        }
        previous = Some(holder);
    }
    Holders {
        records,
        changed: resized(engine.index(), path),
    }
}

/// Whether the file at `path` no longer has the size `index` read: a stat of it now answers another, or none.
fn resized(index: &Index, path: &str) -> bool {
    std::fs::metadata(index.root().join(path))
        .map_or(true, |now| index.size(path) != Some(now.len()))
}

/// `: <lines> in <files>`, the lines and files a pattern matched, or `: <files>` alone where `files_only` lists the
/// files alone: `the first` where the limit stopped the search, and `at least` where a file that would not read or a
/// cancellation leaves the count short.
fn counts(matches: &Matches<'_>, files_only: bool) -> String {
    let lead = if matches.truncated() {
        "the first "
    } else if matches.cancelled() || !matches.failures().is_empty() {
        "at least "
    } else {
        ""
    };
    let files = counted(matches.files().len(), "file", "files");
    if files_only {
        return format!(": {lead}{files}");
    }
    format!(
        ": {lead}{} in {files}",
        counted(matches.lines(), "line", "lines")
    )
}

/// `: no line matches`, for a pattern that matched nothing, with the likely mistake of a pattern that assumes `.*`
/// crosses lines.
fn no_match(pattern: &str) -> String {
    let mut text = ": no line matches".to_owned();
    if pattern.contains(".*") || pattern.contains(".+") {
        text.push_str(" - a match never crosses a line, so search the most distinctive part alone");
    }
    text
}

/// The lines that end a section that matched: what the limit left out, and, where the content index narrowed the
/// search, that the files left unsearched are the only others that can match.
fn footers(matches: &Matches<'_>, shape: &Shape) -> Vec<String> {
    let mut footers = Vec::new();
    if matches.truncated() && !matches.cancelled() {
        let limit = if shape.files_only {
            counted(shape.limit, "file", "files")
        } else {
            counted(shape.limit, "line", "lines")
        };
        footers.push(format!(
            "(the limit of {limit} stopped the search with {} unsearched{} - raise limit, or narrow with path or glob)",
            counted(matches.unsearched(), "file", "files"),
            bound(matches)
        ));
    }
    footers
}

/// `, the only other files that can match`, where the content index narrowed the search and it left files unsearched,
/// as of the content the build read, and ` besides <n> not read` where files over the size bound or unreadable could
/// match too; empty otherwise.
fn bound(matches: &Matches<'_>) -> String {
    let unsearched = matches.unsearched();
    if unsearched == 0 || matches.narrowing() != Narrowing::Narrowed {
        return String::new();
    }
    let files = if unsearched == 1 { "file" } else { "files" };
    let unread = matches.oversized() + matches.failures().len();
    if unread == 0 {
        format!(", the only other {files} that can match")
    } else {
        format!(", the only other {files} that can match besides {unread} not read")
    }
}

/// `also in: ` and the files at `left` of `files`, each with its count of matching lines unless `files_only` lists the
/// files alone, consecutive files of one directory under it once, as `dir/{a.rs (2), b.rs (1)}`, as many as fit `room`
/// bytes, and a count of the rest.
fn also_in(files: &[File<'_>], left: &[usize], room: usize, files_only: bool) -> String {
    let mut text = "also in: ".to_owned();
    let mut listed = 0;
    let mut at = 0;
    while at < left.len() {
        let dir = parent(&files[left[at]].path);
        let run = left[at..]
            .iter()
            .take_while(|&&file| parent(&files[file].path) == dir)
            .count();
        let names: Vec<String> = left[at..at + run]
            .iter()
            .map(|&file| {
                let path = &files[file].path;
                let name = path
                    .rsplit_once('/')
                    .map_or(path.as_str(), |(_, name)| name);
                if files_only {
                    line(name).into_owned()
                } else {
                    format!("{} ({})", line(name), files[file].hits)
                }
            })
            .collect();
        let group = match (dir, names.as_slice()) {
            (Some(dir), [one]) => format!("{dir}/{one}"),
            (Some(dir), _) => format!("{dir}/{{{}}}", names.join(", ")),
            (None, _) => names.join(", "),
        };
        if text.len() + group.len() + 2 > room {
            break;
        }
        if listed > 0 {
            text.push_str(", ");
        }
        text.push_str(&group);
        listed += run;
        at += run;
    }
    let rest = left.len() - listed;
    let noun = if rest == 1 { "file" } else { "files" };
    match (listed, rest) {
        (_, 0) => {}
        (0, _) => return format!("(also in {rest} more {noun})"),
        _ => {
            let _ = write!(text, " and {rest} more {noun}");
        }
    }
    text
}

/// `pattern` as a header shows it: whole, or its first [`PATTERN_BYTES`] bytes and a count of the rest.
fn shown(pattern: &str) -> String {
    let mut cut = PATTERN_BYTES.min(pattern.len());
    while !pattern.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut text = line(&pattern[..cut]).into_owned();
    if cut < pattern.len() {
        let _ = write!(text, " [... omitted {} bytes]", pattern.len() - cut);
    }
    text
}

/// The directory of `path`, or `None` for a file at the root.
fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(dir, _)| dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_section_keeps_its_size_and_the_larger_ones_split_the_rest_within_the_budget() {
        assert_eq!(shares(&[100, 5000, 5000], 2000), [100, 950, 950]);
        assert_eq!(shares(&[700, 5000], 1200), [600, 600]);
        assert_eq!(shares(&[500; 8], 600).iter().sum::<usize>(), 600);
    }
}
