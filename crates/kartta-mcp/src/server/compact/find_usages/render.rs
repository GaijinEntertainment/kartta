//! The plain lines of the compact `find_usages`: a section per definition a subject selects, headed by what it
//! resolved to and its counts, then the files that use it, a line each use, cut to a shared budget that names what it
//! leaves out.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::ops::Range;
use std::path::Path;

use kartta::confidence::{self, Certainty};
use kartta::{
    Access, Ambiguous, Definition, Engine, FileScope, Graph, Selector, UnmatchedKind, is_referent,
};
use kartta_fs::Index;

use super::{
    FileUsers, ImplementorsLeftOut, Namesakes, REACH_DEPTH, Reached, Row, Section, SpanReach,
    Subject, USE_FILES, Usages, Used, WALKED,
};
use crate::render::{
    Graphless, SUGGESTIONS, are_twins, kind, one_or_two, span, uses_it, why_unbound,
};
use crate::server::compact::{counted, echoed, left_out_line};

/// How many bytes an answer holds before its sections are cut, the line that names its repository among them: a client
/// moves a tool result past 50,000 characters out of the agent's context, and agent runs read a usages answer of about
/// 5,000.
const BUDGET: usize = 20_000;

/// The bytes the legend of the marks and the note on file-level code take at most, held back from the sections.
const LEGEND_BYTES: usize = 540;

/// The fewest bytes a cut section keeps.
const FLOOR: usize = 600;

/// The bytes a row's line of code is reckoned at before its file is read.
const TEXT_ESTIMATE: usize = 60;

/// How many bytes of a line of code a row shows: past them the line is cut at a character and ends with `…`.
const LINE_BYTES: usize = 160;

/// The fewest bytes a row takes beside its line of code and the names in its brackets: a block whose rows cannot fit at
/// this size is left out before its file is read.
const ROW_BYTES_LEAST: usize = 17;

/// How many files a list reads that then do not fit before it leaves out the rest unread: thousands may follow, and a
/// read of each can take the call past 1 s.
const MISFITS_READ: usize = 100;

/// The most bytes a file-level user's block takes past its path: the mark of a file changed since indexed, its row's
/// line number, its line of code cut at [`LINE_BYTES`], its label and its mark.
const TOP_LEVEL_ROW_BYTES_MOST: usize = CHANGED.len() + LINE_BYTES + 59;

/// How many bytes a line that names what a cut left out holds before it counts the rest.
const NAMED_BYTES: usize = 1000;

/// What a span that overlaps no definition says.
const NO_DEFINITION: &str =
    "no definition overlaps these lines: file-scope code alone, which does not make the edit safe";

/// How many of the sites that bound no definition a section lists.
const AMBIGUOUS_LISTED: usize = crate::render::AMBIGUOUS_LISTED;

/// Why a call or a use of a name that several definitions have bound none.
const SEVERAL: &str = "several may be meant";

/// What follows the path of a file that is gone or changed since the index read it.
const CHANGED: &str = " (changed since indexed)";

/// The line that ends an answer showing a file marked [`CHANGED`], outside the budget.
const CHANGED_LINE: &str = "a file marked (changed since indexed) is not as the index read it, so a use may sit on \
                            another line now; index_stats with root and refresh: true reads it again";

/// Writes the answer of `subjects`, read from the files of `index`, and the line that names the subjects past
/// those a call answers. An answer that passes [`BUDGET`] is written again, each list then leaving the later ones the
/// bytes they take at least, and a span showing the definitions of widest reach that fit. Where the sections together
/// still take more, each list names fewer files.
pub(super) fn answer(index: &Index, subjects: &[Subject<'_>], left_out: &[String]) -> String {
    let mut drafts: Vec<Draft<'_, '_>> = subjects.iter().flat_map(drafts).collect();
    let echoes: Vec<String> = (left_out.iter())
        .map(|subject| echoed(subject).into_owned())
        .collect();
    let tail = left_out_line(&echoes, "subject", "subjects")
        .map_or_else(String::new, |line| format!("\n\n{line}"));
    let usable = BUDGET.saturating_sub(tail.len() + LEGEND_BYTES + 2 * drafts.len());
    let mut writer = Writer::new(Texts::new(index));
    let answer = writer.answer(&drafts, usable, &tail);
    let repository = "[repository ]\n".len() + index.root().as_os_str().len();
    if answer.len() + repository <= BUDGET {
        return answer;
    }
    let usable = usable.saturating_sub(repository);
    writer.measure(&mut drafts);
    let mut smallest_first: Vec<&mut Draft<'_, '_>> = drafts.iter_mut().collect();
    smallest_first.sort_by_key(|draft| (draft.overlapping.is_some(), draft.takes_least()));
    let (mut room, sections) = (usable, smallest_first.len());
    for (at, draft) in smallest_first.into_iter().enumerate() {
        draft.narrow(room / (sections - at));
        room = room.saturating_sub(draft.takes_least());
    }
    if drafts.iter().map(Draft::takes_least).sum::<usize>() > usable {
        writer.name_bytes = NAMED_BYTES / drafts.len();
        writer.measure(&mut drafts);
    }
    let name_bytes = writer.name_bytes;
    let mut writer = Writer::new(writer.texts);
    writer.name_bytes = name_bytes;
    writer.answer(&drafts, usable, &tail)
}

/// The line that says what a name that selected no symbol names instead, among the definitions of the `searched`
/// graphs: the engine's reading of the miss, else the nearest names a search finds.
pub(super) fn missed(searched: &[(&str, &Graph)], named: Selector<'_>) -> String {
    let name = echoed(named.name);
    let mut asked = format!("no symbol {name}");
    if let Some(prefix) = named.path_prefix {
        let _ = write!(asked, " in {prefix}");
    }
    if let Some(line) = named.line {
        let _ = write!(asked, " on line {line}");
    }
    let Some(instead) =
        kartta::unmatched(searched.iter().copied(), named, is_referent, SUGGESTIONS)
    else {
        let near: Vec<String> =
            (kartta::suggestions(searched.iter().copied(), named.name, SUGGESTIONS).iter())
                .map(|(family, definition)| place(family, definition))
                .collect();
        if near.is_empty() {
            return format!("{asked}, and no name near it - grep finds text that is no symbol");
        }
        return format!("{asked}; the nearest names: {}", near.join("; "));
    };
    let said = match instead.kind {
        UnmatchedKind::Several => format!("{name} ends several names; pin one as Name@path:line"),
        UnmatchedKind::OffLine => format!("{asked}; it names"),
        UnmatchedKind::OneEdit => format!("no symbol {name}; names one edit from it"),
        UnmatchedKind::OtherKind => {
            format!("{name} names no definition whose uses the graph records; it names")
        }
        _ => format!("{asked}; it names, elsewhere"),
    };
    let listed: Vec<String> = (instead.listed.iter())
        .map(|(family, definition)| place(family, definition))
        .collect();
    let more = instead.total - instead.listed.len();
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!("{said}: {}{more}", listed.join("; "))
}

/// The line that says why no code graph answers for `file`, which the index holds.
pub(super) fn graphless(engine: &Engine, file: &str) -> String {
    let family = engine.graph_of(file).map(|(family, _)| family);
    match Graphless::of(engine, file, family) {
        Graphless::Symlink(_) => {
            format!("{file} is a symlink, and no code graph holds one - name its target")
        }
        Graphless::Special => {
            format!("{file} is a socket, a fifo or a device node, and no code graph holds one")
        }
        Graphless::Unclaimed => {
            format!("{file}: no language kartta reads holds it, so no graph does - grep it")
        }
        Graphless::Unbuilt(language) => {
            format!("{file}: {language} reads it, and the index was built without it")
        }
        Graphless::Declined { language, reason } => {
            format!("{file}: {language} leaves it out of its graph: {reason}")
        }
        Graphless::Unheld(family) => format!("{file}: the {family} graph holds no record of it"),
    }
}

/// A definition as a line names it to pin: its qualified name, its language and kind, and where it starts.
fn place(family: &str, definition: &Definition<'_>) -> String {
    format!(
        "{} ({family} {}) {}:{}",
        definition.qualified_name,
        kind(definition.kind),
        definition.file,
        definition.line
    )
}

/// `names` joined by `, `, as many as fit [`NAMED_BYTES`], and a count of the rest.
fn named(names: impl ExactSizeIterator<Item = String>) -> String {
    named_shown(names, NAMED_BYTES).0
}

/// What [`named`] writes, and how many of `names` it shows.
fn named_shown(names: impl ExactSizeIterator<Item = String>, bytes: usize) -> (String, usize) {
    let total = names.len();
    let mut joined = String::new();
    let mut shown = 0;
    for name in names {
        if shown > 0 && joined.len() + name.len() > bytes {
            break;
        }
        if shown > 0 {
            joined.push_str(", ");
        }
        joined.push_str(&name);
        shown += 1;
    }
    if shown < total {
        let _ = write!(joined, " and {} more", total - shown);
    }
    (joined, shown)
}

/// The marks of the loosely bound sites, each with the least confidence it marks and what its legend says of it: a
/// `~` mark where the explicit set says `likely`, named for the tier that bound the site, and `?` where it says
/// `guess`.
const MARKS: [(u8, &str, &str); 6] = [
    (
        confidence::PACKAGE,
        " ~package",
        "~package bound in the caller's package",
    ),
    (
        confidence::RE_EXPORT,
        " ~import",
        "~import bound through what the caller's file imports or includes, or to one of several overloads",
    ),
    (
        confidence::UNIQUE,
        " ~unique",
        "~unique bound to its name's one definition",
    ),
    (
        confidence::MADE,
        " ~macro",
        "~macro bound to what a macro writes",
    ),
    (
        confidence::SAME_DIR,
        " ~dir",
        "~dir bound to its name's one definition in the caller's directory",
    ),
    (0, " ?", "? bound by name alone"),
];

/// The place in [`MARKS`] of the mark of a site bound at `bound`; `None` for one the explicit set leaves unmarked.
fn mark(bound: u8) -> Option<usize> {
    if Certainty::of(bound) == Certainty::Certain {
        return None;
    }
    MARKS.iter().position(|(least, _, _)| bound >= *least)
}

/// The line that counts the uses `exact` left out of a section.
fn loose(left_out: usize) -> String {
    format!(
        "exact left out {} bound loosely; a call without it lists every use",
        counted(left_out, "use", "uses")
    )
}

/// One section as it is planned before its files are read: lines it always holds, and lists a budget cuts.
#[derive(Debug, Default)]
struct Draft<'s, 'g> {
    pieces: Vec<Piece<'s, 'g>>,
    /// The bytes each piece takes at least, measured once an answer has passed [`BUDGET`]; empty before.
    least: Vec<usize>,
    /// The definitions of a span's section, which give way to the budget whole.
    overlapping: Option<Overlapping<'g>>,
}

/// The definitions a span of `file` overlaps, each by its reach and the pieces that show it, in the order of the lines.
#[derive(Debug)]
struct Overlapping<'g> {
    file: &'g str,
    definitions: Vec<(usize, Range<usize>)>,
}

impl Overlapping<'_> {
    /// The line that counts the definitions left out and names the calls that answer them.
    fn rest(&self, left_out: usize) -> String {
        format!(
            "{}, none of wider reach than those shown: find_usages of a shorter range or of one by name shows them, \
             and of {} the users of the whole file",
            counted(
                left_out,
                "more definition overlaps",
                "more definitions overlap"
            ),
            self.file
        )
    }
}

/// One part of a section.
#[derive(Debug)]
enum Piece<'s, 'g> {
    /// A line written whatever the budget.
    Line(String),
    /// Files that use the subject, a block each, cut at a block, the rest named with their counts.
    Files(Vec<Block<'s, 'g>>),
    /// The sites that bound no definition, a line each, cut at a line.
    Unbound(Unbound<'s, 'g>),
    /// The files whose top level uses the subject or a caller, a block each, cut at a block.
    TopLevel(TopLevel<'s, 'g>),
}

/// The files of one level whose top level uses the subject, or calls a caller one level nearer, as a section lists
/// them.
#[derive(Debug)]
struct TopLevel<'s, 'g> {
    head: String,
    files: Vec<&'s FileScope<'g>>,
}

/// One file's rows.
#[derive(Debug)]
struct Block<'s, 'g> {
    file: &'g str,
    rows: Vec<&'s Row<'g>>,
    /// Whether every row sits in test code, which the file's line says once.
    test: bool,
}

impl Block<'_, '_> {
    /// The fewest bytes its rows take, reckoned without their lines of code.
    fn bytes_least(&self) -> usize {
        (self.rows.iter())
            .map(|row| {
                let holder = match row.used {
                    Used::Implements { .. } => 0,
                    _ => row.holder.qualified_name.len(),
                };
                ROW_BYTES_LEAST + holder + row.target.map_or(0, str::len)
            })
            .sum()
    }
}

/// The sites of a name that bound no definition, as a section lists them.
#[derive(Debug)]
struct Unbound<'s, 'g> {
    head: String,
    sites: Vec<&'s Ambiguous<'g>>,
    /// How many of the counted sites lie in vendored code, counted and not listed.
    vendored: usize,
    /// The engine's count of the sites, those in vendored code included.
    total: usize,
}

impl Draft<'_, '_> {
    fn line(&mut self, line: String) {
        self.pieces.push(Piece::Line(line));
    }

    /// The bytes the pieces before the one `at` leave it: a line's own, and a list's least where it is measured.
    fn held_back(&self, at: usize) -> usize {
        match &self.pieces[at] {
            Piece::Line(line) => line.len() + 1,
            _ => self.least.get(at).copied().unwrap_or(0),
        }
    }

    /// The bytes the section takes at least, 0 before its pieces are measured.
    fn takes_least(&self) -> usize {
        self.least.iter().sum()
    }

    /// Leaves out the definitions of a span that `share` bytes do not hold at their least, those of widest reach
    /// shown, the first always, as `impact_of_edit` ranks them, and adds the line that counts the others.
    fn narrow(&mut self, share: usize) {
        let whole = self.takes_least();
        let Some(overlapping) = self.overlapping.as_mut().filter(|_| whole > share) else {
            return;
        };
        let rest = overlapping.rest(overlapping.definitions.len()).len() + 1;
        let definitions = &mut overlapping.definitions;
        let Some(end) = definitions.last().map(|(_, pieces)| pieces.end) else {
            return;
        };
        let least = |pieces: &Range<usize>| self.least[pieces.clone()].iter().sum::<usize>();
        let all: usize = definitions.iter().map(|(_, pieces)| least(pieces)).sum();
        let mut room = share.saturating_sub(whole - all + rest);
        definitions.sort_by_key(|(reach, _)| Reverse(*reach));
        let shown = (definitions.iter())
            .take_while(|(_, pieces)| {
                let fits = least(pieces) <= room;
                room = room.saturating_sub(least(pieces));
                fits
            })
            .count();
        let mut left_out = definitions.split_off(shown.clamp(1, definitions.len()));
        if left_out.is_empty() {
            return;
        }
        let rest = overlapping.rest(left_out.len());
        self.least.insert(end, rest.len() + 1);
        self.pieces.insert(end, Piece::Line(rest));
        left_out.sort_by_key(|(_, pieces)| Reverse(pieces.start));
        for (_, pieces) in left_out {
            self.least.drain(pieces.clone());
            self.pieces.drain(pieces);
        }
    }

    /// The bytes the section is reckoned to take written whole, each line of code at [`TEXT_ESTIMATE`].
    fn estimate(&self) -> usize {
        let row = |row: &Row<'_>| 24 + TEXT_ESTIMATE + row.holder.qualified_name.len();
        (self.pieces.iter())
            .map(|piece| match piece {
                Piece::Line(line) => line.len() + 1,
                Piece::Files(blocks) => (blocks.iter())
                    .map(|block| {
                        block.file.len() + 1 + block.rows.iter().map(|at| row(at)).sum::<usize>()
                    })
                    .sum(),
                Piece::Unbound(unbound) => {
                    unbound.head.len()
                        + unbound.sites.len().min(AMBIGUOUS_LISTED) * (40 + TEXT_ESTIMATE)
                }
                Piece::TopLevel(top) => {
                    (top.files.iter())
                        .map(|scope| scope.file.len() + 40 + TEXT_ESTIMATE)
                        .sum::<usize>()
                        + top.head.len()
                }
            })
            .sum()
    }
}

/// The drafts of a subject's sections, its namesakes' line opening the first.
fn drafts<'s, 'g>(subject: &'s Subject<'g>) -> Vec<Draft<'s, 'g>> {
    let mut drafts: Vec<Draft<'s, 'g>> = (subject.sections.iter())
        .map(|section| match section {
            Section::Symbol(usages) => symbol(usages),
            Section::File(users) => file(users),
            Section::Span(reach) => lines(reach),
            Section::Said(line) | Section::Missed(line, _) => {
                let mut draft = Draft::default();
                draft.line(format!("== {}", echoed(subject.written.trim())));
                draft.line(line.clone());
                draft
            }
        })
        .collect();
    if let (Some(namesakes), Some(first)) = (&subject.namesakes, drafts.first_mut()) {
        first
            .pieces
            .insert(0, Piece::Line(namesakes_line(namesakes, &subject.sections)));
    }
    drafts
}

/// The line that names the definitions a name selects past the `answered` ones, with their counts of sites and the uses
/// those counts hold none of, to pin one, and says which no pin tells from an answered one.
fn namesakes_line(namesakes: &Namesakes<'_>, answered: &[Section<'_>]) -> String {
    let mut line = format!(
        "{} names {} definitions; {} answered below",
        namesakes.name,
        namesakes.total,
        answered.len()
    );
    if !namesakes.others.is_empty() {
        let others = (namesakes.others.iter()).map(|(definition, sites, unrecorded)| {
            let unrecorded =
                unrecorded.map_or_else(String::new, |uses| format!(", {uses} unrecorded"));
            let twin = answered.iter().any(|section| {
                matches!(section, Section::Symbol(usages) if are_twins(&usages.symbol, definition))
            });
            let twin = if twin {
                " (no pin tells it from the one below on that line)"
            } else {
                ""
            };
            format!(
                "{} ({}, {}{unrecorded}) {}:{}{twin}",
                definition.qualified_name,
                kind(definition.kind),
                counted(*sites, "site", "sites"),
                definition.file,
                definition.line
            )
        });
        let _ = write!(line, "; pin another as Name@path:line - {}", named(others));
    }
    line
}

/// The blocks of `rows`, a file each, the files whose rows all sit in test code last, in the order `rank` gives.
fn blocks<'s, 'g, K: Ord>(
    rows: impl Iterator<Item = &'s Row<'g>>,
    rank: impl Fn(&Block<'s, 'g>) -> K,
) -> Vec<Block<'s, 'g>>
where
    'g: 's,
{
    let mut by_file: Vec<Block<'s, 'g>> = Vec::new();
    let mut at: HashMap<&'g str, usize> = HashMap::new();
    for row in rows {
        let slot = *at.entry(row.file).or_insert_with(|| {
            by_file.push(Block {
                file: row.file,
                rows: Vec::new(),
                test: true,
            });
            by_file.len() - 1
        });
        let block = &mut by_file[slot];
        block.test &= row.holder.flags.is_test();
        block.rows.push(row);
    }
    for block in &mut by_file {
        block.rows.sort_by_key(|row| (row.line, row.holder.line));
    }
    by_file.sort_by_key(|block| (block.test, rank(block)));
    by_file
}

/// The draft of one symbol's section: its header, the files that use it directly, the files whose top level does,
/// each deeper level of callers, and the sites of its name that bound none.
fn symbol<'s, 'g>(usages: &'s Usages<'g>) -> Draft<'s, 'g> {
    let mut draft = Draft::default();
    draft.line(symbol_head(usages));
    let direct = blocks(usages.rows.iter().filter(|row| row.depth == 1), |block| {
        block.file
    });
    if !direct.is_empty() {
        draft.pieces.push(Piece::Files(direct));
    }
    draft
        .pieces
        .extend(top_level(usages, 1).map(Piece::TopLevel));
    for depth in 2..=usages.depth {
        let (tests, callers): (Vec<&Row<'g>>, Vec<&Row<'g>>) = (usages.rows.iter())
            .filter(|row| row.depth == depth)
            .partition(|row| row.holder.flags.is_test());
        let level = blocks(callers.into_iter(), |block| block.file);
        let callers = level.iter().map(|block| block.rows.len()).sum::<usize>();
        let top = top_level(usages, depth);
        if level.is_empty() && tests.is_empty() {
            if let Some(top) = top {
                draft.line(format!(
                    "-- {depth} calls away: file-level code of {}; no bound use inside a definition",
                    counted(top.files.len(), "file", "files")
                ));
                draft.pieces.push(Piece::TopLevel(top));
            }
            continue;
        }
        let mut head = format!(
            "-- {depth} calls away: {} in {}",
            counted(callers, "caller", "callers"),
            counted(level.len(), "file", "files")
        );
        if !tests.is_empty() {
            let mut files: Vec<&str> = tests.iter().map(|row| row.file).collect();
            files.sort_unstable();
            files.dedup();
            let _ = write!(
                head,
                ", and {} in {} not listed",
                counted(tests.len(), "test caller", "test callers"),
                counted(files.len(), "file", "files")
            );
        }
        if let Some(top) = &top {
            let _ = write!(
                head,
                "; file-level code of {}",
                counted(top.files.len(), "file", "files")
            );
        }
        draft.line(head);
        if !level.is_empty() {
            draft.pieces.push(Piece::Files(level));
        }
        draft.pieces.extend(top.map(Piece::TopLevel));
    }
    symbol_tail(&mut draft, usages);
    draft
}

/// The header of a symbol's section: what it resolved to, and the sites it counts by kind.
fn symbol_head(usages: &Usages<'_>) -> String {
    let symbol = &usages.symbol;
    let mut counts = [
        ("call", "calls", 0),
        ("read", "reads", 0),
        ("write", "writes", 0),
        ("update", "updates", 0),
        ("type use", "type uses", 0),
        ("implementor", "implementors", 0),
        ("override", "overrides", 0),
        ("implementation", "implementations", 0),
    ];
    let mut files: Vec<&str> = Vec::new();
    for row in usages.rows.iter().filter(|row| row.depth == 1) {
        let at = match row.used {
            Used::Call(_) | Used::CallOnOutside(_) => 0,
            Used::Access(Access::Read) | Used::Use => 1,
            Used::Access(Access::Write) => 2,
            Used::Access(Access::Update) => 3,
            Used::Access(Access::Type) => 4,
            Used::Implements { .. } => 5,
            Used::Overrides {
                implements: false, ..
            } => 6,
            Used::Overrides {
                implements: true, ..
            } => 7,
        };
        counts[at].2 += 1;
        files.push(row.file);
    }
    files.sort_unstable();
    files.dedup();
    let named: Vec<String> = (counts.iter())
        .filter(|(_, _, count)| *count > 0)
        .map(|(one, many, count)| counted(*count, one, many))
        .collect();
    let mut head = format!(
        "== {} ({} {}) {}: ",
        symbol.qualified_name,
        usages.family,
        kind(symbol.kind),
        span(symbol)
    );
    let top = usages
        .top_level
        .iter()
        .filter(|scope| scope.depth == 1)
        .count();
    if !named.is_empty() {
        let _ = write!(
            head,
            "{} in {}",
            named.join(", "),
            counted(files.len(), "file", "files")
        );
        if top > 0 {
            let _ = write!(
                head,
                "; file-level code of {}",
                counted(top, "file", "files")
            );
        }
    } else if top > 0 {
        let _ = write!(
            head,
            "file-level code of {}; no bound use inside a definition",
            counted(top, "file", "files")
        );
    } else {
        head.push_str("no bound use");
    }
    head
}

/// The files whose top level uses the symbol, at `depth` 1, or calls a caller one level nearer, under the line that
/// counts them; `None` when there are none.
fn top_level<'s, 'g>(usages: &'s Usages<'g>, depth: u32) -> Option<TopLevel<'s, 'g>> {
    let files: Vec<&FileScope<'_>> = (usages.top_level.iter())
        .filter(|scope| scope.depth == depth)
        .collect();
    if files.is_empty() {
        return None;
    }
    let does = if depth == 1 {
        "uses it"
    } else {
        "calls one of them"
    };
    Some(TopLevel {
        head: format!(
            "file-level code of {} {does}:",
            counted(files.len(), "file", "files")
        ),
        files,
    })
}

/// The lines that count the impls that give a type to types its implementors leave out.
fn given_unlisted(draft: &mut Draft<'_, '_>, left_out: &ImplementorsLeftOut) {
    if left_out.blanket_impls > 0 {
        draft.line(format!(
            "{} give it to types they do not name",
            counted(left_out.blanket_impls, "blanket impl", "blanket impls")
        ));
    }
    if left_out.outside_type_impls > 0 {
        draft.line(format!(
            "{} it to types outside the graph",
            counted(left_out.outside_type_impls, "impl gives", "impls give")
        ));
    }
    if left_out.registrations > 0 {
        draft.line(format!(
            "{} register classes that bind to no one type of the graph",
            counted(left_out.registrations, "registration", "registrations")
        ));
    }
}

/// The lines that end a symbol's section: what the walk, the implementors and the overrides left out, why it has no
/// use, and the sites of its name that bound none.
fn symbol_tail<'s, 'g>(draft: &mut Draft<'s, 'g>, usages: &'s Usages<'g>) {
    draft.pieces.extend(unfollowed(usages).map(Piece::Line));
    if usages.unexpanded > 0 {
        draft.line(format!(
            "{} {} calls away not followed further",
            counted(usages.unexpanded, "caller", "callers"),
            usages.depth
        ));
    }
    if let Some((cap, whole, turned_away)) = usages.turned_away {
        draft.line(format!(
            "the walk stopped at {cap} symbols: levels past {whole} are partial, {} turned away",
            counted(turned_away, "caller", "callers")
        ));
    }
    let left_out = &usages.implementors_left_out;
    if left_out.past > 0 {
        draft.line(format!("{} more implementors not read", left_out.past));
    }
    if usages.overrides_unlisted > 0 {
        draft.line(format!(
            "{} more overriding or implementing methods not read",
            usages.overrides_unlisted
        ));
    }
    if usages.loose > 0 {
        draft.line(loose(usages.loose));
    }
    given_unlisted(draft, left_out);
    let silent = usages.rows.is_empty()
        && usages.loose == 0
        && usages.top_level.is_empty()
        && usages.ambiguous_total == 0
        && usages.ambiguous_uses.is_empty();
    if let Some(unrecorded) = usages.unrecorded {
        draft.line(format!("the {} graph records {unrecorded}", usages.family));
    } else if silent && usages.local_value {
        draft.line(
            "it is local to the body that declares it, and the graph binds no use of a local value"
                .to_owned(),
        );
    } else if silent {
        draft.line(
            "the graph records no use of it: an entry point, dead code, or a use it cannot see, as dynamic dispatch"
                .to_owned(),
        );
    }
    if usages.ambiguous_total > 0 {
        let noun = if usages.ambiguous.iter().all(|site| site.call) {
            ("call", "calls")
        } else {
            ("call or use", "calls or uses")
        };
        let head = format!(
            "{} of the name bound no definition, since {}; nearest the definition first:",
            counted(usages.ambiguous_total, noun.0, noun.1),
            why_unbound(SEVERAL, usages.ambiguous_total, usages.not_included)
        );
        let sites = unbound(usages, &usages.ambiguous, usages.ambiguous_total, head);
        draft.pieces.push(Piece::Unbound(sites));
    }
    if usages.ambiguous_other_arity > 0 {
        draft.line(format!(
            "{} of the name bound no definition at a count of arguments it does not take; none of them can call it",
            counted(usages.ambiguous_other_arity, "call", "calls")
        ));
    }
    if !usages.ambiguous_uses.is_empty() {
        let uses = usages.ambiguous_uses.len();
        let head = format!(
            "{} of the name outside a call bound no definition, since {SEVERAL}; nearest the definition first:",
            counted(uses, "use", "uses")
        );
        let sites = unbound(usages, &usages.ambiguous_uses, uses, head);
        draft.pieces.push(Piece::Unbound(sites));
    }
}

/// The `sites` of a symbol's name that bound no definition under `head`, of the `total` the engine counts, those in
/// vendored code counted apart when the symbol is not vendored.
fn unbound<'s, 'g>(
    usages: &Usages<'g>,
    sites: &'s [Ambiguous<'g>],
    total: usize,
    head: String,
) -> Unbound<'s, 'g> {
    let vendored_symbol = usages.symbol.flags.is_vendored();
    let (sites, vendored): (Vec<&Ambiguous<'g>>, Vec<&Ambiguous<'g>>) =
        (sites.iter()).partition(|site| vendored_symbol || !site.site_of.flags.is_vendored());
    Unbound {
        head,
        sites,
        vendored: vendored.len(),
        total,
    }
}

/// The line that says which direct users of a symbol the depth the call asked for does not follow, when it is past the
/// first and there are any.
fn unfollowed(usages: &Usages<'_>) -> Option<String> {
    let depth = usages.depth;
    match usages.unfollowed {
        _ if depth == 1 => None,
        None => Some(format!(
            "depth {depth} reaches no further for this {}, which lists its direct users alone; find_usages of a \
             function, a method or a macro among them by name follows its callers",
            kind(usages.symbol.kind)
        )),
        Some(0) => None,
        Some(users) => Some(format!(
            "{} not run it, so depth {depth} does not follow {} callers",
            counted(users, "direct user does", "direct users do"),
            if users == 1 {
                "that user's"
            } else {
                "those users'"
            }
        )),
    }
}

/// The line that says a file's section follows no depth past its definitions' direct users, when the call asked for
/// one.
fn deeper(users: &FileUsers<'_>) -> Option<String> {
    (users.depth > 1).then(|| {
        format!(
            "depth {} reaches no further for a file, which lists the direct users of each definition; find_usages of \
             a function, a method or a macro by name follows its callers",
            users.depth
        )
    })
}

/// The line that names the definitions of a file whose users went unread, each with the count of files that use its
/// name.
fn unread(users: &FileUsers<'_>) -> Option<String> {
    (!users.unresolved.is_empty()).then(|| {
        let names = (users.unresolved.iter()).map(|(name, files)| format!("{name} {files}"));
        format!(
            "the users of {} whose names more than {USE_FILES} files use went unread, each with that count of files: \
             {}; find_usages of one by name lists them",
            counted(users.unresolved.len(), "definition", "definitions"),
            names.collect::<Vec<_>>().join(", ")
        )
    })
}

/// The line that counts the files whose top level names only a member of a file's definitions, which go unlisted.
fn members_only(users: &FileUsers<'_>) -> Option<String> {
    let (one, many) = if users.top_level.is_empty() {
        ("file", "files")
    } else {
        ("more file", "more files")
    };
    (users.top_level_members > 0).then(|| {
        format!(
            "file-level code of {} names only a member of its types or namespaces: unlisted",
            counted(users.top_level_members, one, many)
        )
    })
}

/// The header of a file's section: its definitions, the other files that use them, the files whose top level does, and
/// its importers.
fn file_head(users: &FileUsers<'_>, using: usize) -> String {
    let mut head = format!(
        "== {} ({}): {}, used from {}",
        users.file,
        users.family,
        counted(users.definitions, "definition", "definitions"),
        counted(using, "other file", "other files"),
    );
    if !users.top_level.is_empty() {
        let _ = write!(
            head,
            "; file-level code of {}",
            counted(users.top_level.len(), "file", "files")
        );
    }
    let _ = write!(
        head,
        "; imported or included by {}",
        counted(users.included_by.len(), "file", "files")
    );
    head
}

/// The draft of a file's section: its header, the files that use its definitions, the files whose top level does, the
/// importers that use none, and the calls of its names that bound none.
fn file<'s, 'g>(users: &'s FileUsers<'g>) -> Draft<'s, 'g> {
    let mut draft = Draft::default();
    let using = blocks(users.rows.iter(), |block| {
        (Reverse(block.rows.len()), block.file)
    });
    let top = (!users.top_level.is_empty()).then(|| TopLevel {
        head: format!(
            "file-level code of {} uses its definitions:",
            counted(users.top_level.len(), "file", "files")
        ),
        files: users.top_level.iter().collect(),
    });
    draft.line(file_head(users, using.len()));
    if let Some(includers) = users.includers {
        draft.line(format!("the {} graph counts {includers}", users.family));
    }
    if users.loose > 0 {
        draft.line(loose(users.loose));
    }
    draft.pieces.extend(deeper(users).map(Piece::Line));
    draft.pieces.extend(unread(users).map(Piece::Line));
    for unrecorded in &users.unrecorded {
        draft.line(format!("the {} graph records {unrecorded}", users.family));
    }
    let used: HashSet<&str> = (using.iter().map(|block| block.file))
        .chain(users.top_level.iter().map(|scope| scope.file))
        .collect();
    let only: Vec<String> = (users.included_by.iter())
        .filter(|includer| !used.contains(**includer))
        .map(|includer| (*includer).to_owned())
        .collect();
    if !using.is_empty() {
        draft.pieces.push(Piece::Files(using));
    }
    draft.pieces.extend(top.map(Piece::TopLevel));
    draft.pieces.extend(members_only(users).map(Piece::Line));
    if !only.is_empty() {
        draft.line(format!(
            "imported or included by {} with no use listed: {}",
            counted(only.len(), "more file", "more files"),
            named(only.into_iter())
        ));
    }
    if users.implementors_unlisted > 0 {
        draft.line(format!(
            "{} more implementors not read",
            users.implementors_unlisted
        ));
    }
    if users.outside_type_impls > 0 {
        draft.line(format!(
            "{} its traits to types outside the graph",
            counted(users.outside_type_impls, "impl gives", "impls give")
        ));
    }
    if !users.ambiguous.is_empty() {
        let total: usize = users.ambiguous.iter().map(|(_, count)| count).sum();
        draft.line(format!(
            "{} of these names bound no definition, since {}: {}",
            counted(total, "call", "calls"),
            why_unbound(SEVERAL, total, users.not_included),
            named((users.ambiguous.iter()).map(|(name, count)| format!("{name} {count}")))
        ));
    }
    if !users.ambiguous_other_arity.is_empty() {
        let total: usize = (users.ambiguous_other_arity.iter())
            .map(|(_, count)| count)
            .sum();
        let names =
            (users.ambiguous_other_arity.iter()).map(|(name, count)| format!("{name} {count}"));
        draft.line(format!(
            "{} of these names bound no definition at a count of arguments the definition here does not take, so \
             none calls it: {}",
            counted(total, "call", "calls"),
            named(names)
        ));
    }
    draft
}

/// The draft of a span's section: its header, then each definition it overlaps with the reach of a change to it and
/// its direct callers or users.
fn lines<'s, 'g>(reach: &'s SpanReach<'g>) -> Draft<'s, 'g> {
    let mut draft = Draft::default();
    let (start, end) = reach.lines;
    draft.line(format!(
        "== {}:{start}-{end} ({}): {}; imported or included by {}",
        reach.file,
        reach.family,
        counted(
            reach.symbols.len(),
            "definition overlaps",
            "definitions overlap"
        ),
        counted(reach.included_by.len(), "file", "files")
    ));
    if let Some(includers) = reach.includers {
        draft.line(format!("the {} graph counts {includers}", reach.family));
    }
    if reach.loose > 0 {
        draft.line(loose(reach.loose));
    }
    if let Some(unrecorded) = reach.unrecorded {
        draft.line(format!("the {} graph records {unrecorded}", reach.family));
    }
    if reach.symbols.is_empty() {
        draft.line(NO_DEFINITION.to_owned());
    }
    let mut definitions = Vec::new();
    for symbol in &reach.symbols {
        let first = draft.pieces.len();
        draft.line(reached_head(symbol));
        let rows = blocks(symbol.rows.iter(), |block| block.file);
        if !rows.is_empty() {
            draft.pieces.push(Piece::Files(rows));
        }
        if symbol.ambiguous > 0 {
            draft.line(format!(
                "{} of its name bound no definition, since {}",
                counted(symbol.ambiguous, "call", "calls"),
                why_unbound(SEVERAL, symbol.ambiguous, symbol.not_included)
            ));
        }
        if symbol.ambiguous_other_arity > 0 {
            draft.line(format!(
                "{} of its name bound no definition at a count of arguments it does not take; none of them can \
                 call it",
                counted(symbol.ambiguous_other_arity, "call", "calls")
            ));
        }
        draft
            .pieces
            .extend(unwalked(symbol, reach.file).map(Piece::Line));
        definitions.push((symbol.reach, first..draft.pieces.len()));
    }
    draft.overlapping = Some(Overlapping {
        file: reach.file,
        definitions,
    });
    if !reach.included_by.is_empty() {
        let includers = reach.included_by.iter().map(|file| (*file).to_owned());
        draft.line(format!("imported or included by: {}", named(includers)));
    }
    draft
}

/// The line that opens a definition a span overlaps: its direct callers or users and the reach of a change to it.
fn reached_head(symbol: &Reached<'_>) -> String {
    let definition = &symbol.definition;
    let by_depth: Vec<String> = symbol.by_depth.iter().map(ToString::to_string).collect();
    let mut head = format!(
        "-- {} ({}) {}: {}; a change reaches {} within {REACH_DEPTH} calls",
        definition.qualified_name,
        kind(definition.kind),
        span(definition),
        if symbol.users {
            counted(symbol.rows.len(), "direct user", "direct users")
        } else {
            counted(symbol.rows.len(), "direct caller", "direct callers")
        },
        symbol.reach
    );
    if !by_depth.is_empty() {
        let _ = write!(head, " ({} by level)", by_depth.join(", "));
    }
    let _ = write!(
        head,
        " in {}",
        counted(symbol.affected_files, "other file", "other files")
    );
    if symbol.truncated {
        let _ = write!(head, ", the walk stopped at {WALKED} symbols");
    }
    head
}

/// The line that counts the uses of `symbol`, which `file` defines, that its reach leaves out: a function's or a
/// method's as a value or a type's that are no call, and those in file-level code, which it names by file and line for
/// one or two files where that is no longer than their count and the call that lists them.
fn unwalked(symbol: &Reached<'_>, file: &str) -> Option<String> {
    let held = if symbol.value_reads > 0 {
        Some(format!(
            "{} of it as a value, through which code may call it",
            counted(symbol.value_reads, "read", "reads")
        ))
    } else {
        (symbol.type_uses > 0).then(|| {
            format!(
                "{} of it beside calls, outside its own lines, which the reach leaves out",
                counted(symbol.type_uses, "use", "uses")
            )
        })
    };
    let files = &symbol.file_scope;
    let top_level = (!files.is_empty()).then(|| {
        let used = |by: &str| {
            format!(
                "file-level code of {by} {}, which the reach leaves out",
                uses_it(files)
            )
        };
        let listed = format!(
            "{}; find_usages of {}@{file}:{} lists {}",
            used(&counted(files.len(), "file", "files")),
            symbol.definition.qualified_name,
            symbol.definition.line,
            if files.len() == 1 { "it" } else { "them" }
        );
        one_or_two(files)
            .map(|named| used(&named))
            .filter(|named| named.len() <= listed.len())
            .unwrap_or(listed)
    });
    let said: Vec<String> = held.into_iter().chain(top_level).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// What writes the drafts: the lines of code it has read, the marks it has written, a bit each by its place in
/// [`MARKS`], which the legend explains, whether it has listed file-level users past the first level, which the note
/// on file-level code explains, and whether it has marked a file [`CHANGED`].
struct Writer<'i> {
    texts: Texts<'i>,
    marks: u8,
    closure: bool,
    file_level: bool,
    changed: bool,
    /// The bytes of names a list that leaves files out writes before it counts the rest.
    name_bytes: usize,
}

impl<'i> Writer<'i> {
    const fn new(texts: Texts<'i>) -> Self {
        Self {
            texts,
            marks: 0,
            closure: false,
            file_level: false,
            changed: false,
            name_bytes: NAMED_BYTES,
        }
    }

    /// Measures the bytes each piece of `drafts` takes at least.
    fn measure(&mut self, drafts: &mut [Draft<'_, '_>]) {
        for draft in drafts {
            draft.least = (draft.pieces.iter())
                .map(|piece| self.least(piece))
                .collect();
        }
    }

    /// Writes `drafts`, each within its share of `usable` bytes, which holds the bytes it takes at least once they are
    /// measured, `tail` and the legend.
    fn answer(&mut self, drafts: &[Draft<'_, '_>], usable: usize, tail: &str) -> String {
        let full: usize = drafts.iter().map(Draft::estimate).sum();
        let least: usize = drafts.iter().map(Draft::takes_least).sum();
        let floor = if least == 0 { FLOOR } else { 0 };
        let unclaimed = usable.saturating_sub(least);
        let mut answer = String::new();
        let mut allowed = 0;
        for draft in drafts {
            if !answer.is_empty() {
                answer.push_str("\n\n");
            }
            allowed +=
                (draft.takes_least() + unclaimed * draft.estimate() / full.max(1)).max(floor);
            let end = if least == 0 && full <= usable {
                usable
            } else {
                allowed
            };
            let share = end.saturating_sub(answer.len()).max(floor);
            self.draft(&mut answer, draft, share);
        }
        answer.push_str(tail);
        self.legend(&mut answer);
        answer
    }

    /// Writes `draft` into `answer` within `share` bytes, what its later pieces hold back left out of what a list may
    /// take.
    fn draft(&mut self, answer: &mut String, draft: &Draft<'_, '_>, share: usize) {
        let start = answer.len();
        let mut held_back: usize = (0..draft.pieces.len()).map(|at| draft.held_back(at)).sum();
        for (at, piece) in draft.pieces.iter().enumerate() {
            if answer.len() > start {
                answer.push('\n');
            }
            held_back -= draft.held_back(at);
            let room = share.saturating_sub(answer.len() - start + held_back);
            self.piece(answer, piece, room);
        }
    }

    /// The bytes `piece` and the line end before it take where nothing is left for it.
    fn least(&mut self, piece: &Piece<'_, '_>) -> usize {
        let mut written = String::new();
        self.piece(&mut written, piece, 0);
        written.len() + 1
    }

    /// Writes `piece` into `answer`, a list within `room` bytes.
    fn piece(&mut self, answer: &mut String, piece: &Piece<'_, '_>, room: usize) {
        match piece {
            Piece::Line(line) => answer.push_str(line),
            Piece::Files(blocks) => self.files(answer, blocks, room),
            Piece::Unbound(unbound) => self.unbound(answer, unbound, room),
            Piece::TopLevel(top) => self.top_level(answer, top, room),
        }
    }

    /// Writes each block that fits what is left of `room` bytes, the first one always, cut at a row when it alone does
    /// not fit, until [`MISFITS_READ`] were read and did not fit, and a line that names the files of those left out
    /// with their counts of rows.
    fn files(&mut self, answer: &mut String, blocks: &[Block<'_, '_>], room: usize) {
        let start = answer.len();
        let mut left_out: Vec<&Block<'_, '_>> = Vec::new();
        let mut misfits = 0;
        let last = blocks.len().saturating_sub(1);
        for (at, block) in blocks.iter().enumerate() {
            let reserve = if at < last || !left_out.is_empty() {
                self.name_bytes + 64
            } else {
                0
            };
            let smallest = block.file.len() + block.bytes_least() + reserve;
            if at > 0 && (misfits == MISFITS_READ || answer.len() - start + smallest > room) {
                left_out.push(block);
                continue;
            }
            let held = (self.marks, self.closure);
            let mut written = String::new();
            self.block(
                &mut written,
                block,
                if at == 0 {
                    room.saturating_sub(reserve)
                } else {
                    usize::MAX
                },
            );
            if at > 0 && answer.len() - start + 1 + written.len() + reserve > room {
                (self.marks, self.closure) = held;
                misfits += 1;
                left_out.push(block);
                continue;
            }
            if at > 0 {
                answer.push('\n');
            }
            answer.push_str(&written);
            self.changed |= self.texts.changed(block.file);
        }
        if !left_out.is_empty() {
            let (named, _) = named_shown(
                (left_out.iter()).map(|block| format!("{} ({})", block.file, block.rows.len())),
                self.name_bytes,
            );
            let _ = write!(
                answer,
                "\nalso in {}: {named}",
                counted(left_out.len(), "file", "files")
            );
        }
    }

    /// Writes `block`: its file, marked when every row is test code and when it changed since indexed, then a line per
    /// row while `room` bytes hold them, the first always, and a count of the rows past them.
    fn block(&mut self, out: &mut String, block: &Block<'_, '_>, room: usize) {
        out.push_str(block.file);
        if block.test {
            out.push_str(" [test]");
        }
        if self.texts.changed(block.file) {
            out.push_str(CHANGED);
        }
        for (at, row) in block.rows.iter().enumerate() {
            let held = (self.marks, self.closure);
            let line = self.row(block, row);
            if at > 0 && out.len() + 1 + line.len() > room {
                (self.marks, self.closure) = held;
                let _ = write!(out, "\n  +{} more here", block.rows.len() - at);
                return;
            }
            out.push('\n');
            out.push_str(&line);
        }
    }

    /// One row: its line number, the line of code, and what uses the subject there.
    fn row(&mut self, block: &Block<'_, '_>, row: &Row<'_>) -> String {
        let text = self.texts.line(block.file, row.line);
        let mut what = match row.used {
            Used::Call(None) => "call".to_owned(),
            Used::Call(Some(through)) => format!("call through {}", through.qualified_name),
            Used::CallOnOutside(outside) => format!("call through outside type {outside}"),
            Used::Access(Access::Type) => "type use".to_owned(),
            Used::Access(access) => access.label().to_owned(),
            Used::Use => "use".to_owned(),
            Used::Implements {
                depth: 1,
                registered: true,
                ..
            } => "implementor by register".to_owned(),
            Used::Implements {
                depth,
                registered: true,
                ..
            } => format!("implementor by register, {depth} parents away"),
            Used::Implements {
                depth: 1,
                by_methods: false,
                ..
            } => "implementor".to_owned(),
            Used::Implements {
                by_methods: true, ..
            } => "implementor by its methods".to_owned(),
            Used::Implements { depth, .. } => format!("implementor, {depth} parents away"),
            Used::Overrides { depth, implements } => {
                let by = if implements {
                    "implemented"
                } else {
                    "overridden"
                };
                let mut what = format!("{by} by {}", row.holder.qualified_name);
                if depth > 1 {
                    let _ = write!(what, ", {depth} parents away");
                }
                what
            }
        };
        if let Some(target) = row.target {
            let _ = write!(what, " of {target}");
        }
        if !matches!(row.used, Used::Implements { .. } | Used::Overrides { .. }) {
            let inside = if row.in_closure {
                " in a closure in "
            } else {
                " in "
            };
            let _ = write!(what, "{inside}{}", row.holder.qualified_name);
        }
        if row.holder.flags.is_test() && !block.test {
            what.push_str(", test");
        }
        self.closure |= row.in_closure;
        let mark = self.mark(row.confidence);
        format!("  {}: {text}  [{what}]{mark}", row.line)
    }

    /// Writes the head of `unbound` and its sites, a line each, alike sites on one line merged, a site of a file that
    /// changed since indexed marked, while `room` bytes and [`AMBIGUOUS_LISTED`] lines hold them, then counts those
    /// left out and those in vendored code.
    fn unbound(&mut self, answer: &mut String, unbound: &Unbound<'_, '_>, room: usize) {
        let start = answer.len();
        answer.push_str(&unbound.head);
        let mut shown = 0;
        let alike = |left: &&Ambiguous<'_>, right: &&Ambiguous<'_>| {
            (left.site_of, left.line, left.call, left.access)
                == (right.site_of, right.line, right.call, right.access)
        };
        for same in unbound.sites.chunk_by(alike).take(AMBIGUOUS_LISTED) {
            let site = same[0];
            let text = self.texts.line(site.site_of.file, site.line);
            let what = match (site.call, same.len()) {
                (true, 1) => "call".to_owned(),
                (true, calls) => format!("{calls} calls"),
                (false, 1) => site.access.label().to_owned(),
                (false, uses) => format!("{uses} uses, {}", site.access.label()),
            };
            let changed = self.texts.changed(site.site_of.file);
            let line = format!(
                "  {}:{}: {text}  [{what} in {}]{}",
                site.site_of.file,
                site.line,
                site.site_of.qualified_name,
                if changed { CHANGED } else { "" }
            );
            if shown > 0 && answer.len() - start + 1 + line.len() > room {
                break;
            }
            self.changed |= changed;
            answer.push('\n');
            answer.push_str(&line);
            shown += same.len();
        }
        let rest = unbound.total.saturating_sub(shown + unbound.vendored);
        if rest > 0 {
            let _ = write!(answer, "\n  +{rest} more, further from the definition");
        }
        if unbound.vendored > 0 {
            let _ = write!(answer, "\n  +{} in vendored code", unbound.vendored);
        }
    }

    /// Writes the head of `top`, then a block per file, its file, marked when it changed since indexed, and its line as
    /// a row writes one, while `room` bytes hold each at the most it can take, the first always, and a line that names
    /// the files left out, none of them read.
    fn top_level(&mut self, answer: &mut String, top: &TopLevel<'_, '_>, room: usize) {
        let start = answer.len();
        answer.push_str(&top.head);
        self.file_level |= top.files.iter().any(|scope| scope.depth > 1);
        let last = top.files.len().saturating_sub(1);
        for (at, scope) in top.files.iter().enumerate() {
            let reserve = if at < last { self.name_bytes + 64 } else { 0 };
            let most = scope.file.len() + TOP_LEVEL_ROW_BYTES_MOST + reserve;
            if at > 0 && answer.len() - start + 1 + most > room {
                self.top_level_left_out(answer, &top.files[at..]);
                return;
            }
            let text = self.texts.line(scope.file, scope.line);
            let changed = self.texts.changed(scope.file);
            self.changed |= changed;
            let mark = self.mark(scope.confidence);
            let _ = write!(
                answer,
                "\n{}{}\n  {}: {text}  [first use in file-level code]{mark}",
                scope.file,
                if changed { CHANGED } else { "" },
                scope.line
            );
        }
    }

    /// Ends a cut list of file-level users with a line that names the files it left out, each with its mark.
    fn top_level_left_out(&mut self, answer: &mut String, left_out: &[&FileScope<'_>]) {
        let marked = (left_out.iter()).map(|scope| {
            let mark = mark(scope.confidence).map_or("", |at| MARKS[at].1);
            format!("{}{mark}", scope.file)
        });
        let (named, shown) = named_shown(marked, self.name_bytes);
        for scope in &left_out[..shown] {
            self.mark(scope.confidence);
        }
        let _ = write!(
            answer,
            "\nalso in {}: {named}",
            counted(left_out.len(), "file", "files")
        );
    }

    /// The mark of a site bound at `bound`, held for the legend; empty for one the explicit set leaves unmarked.
    fn mark(&mut self, bound: u8) -> &'static str {
        mark(bound).map_or("", |at| {
            self.marks |= 1 << at;
            MARKS[at].1
        })
    }

    /// Ends `answer` with what the marks it holds mean, that an unmarked use is bound exactly and that `exact` leaves
    /// the marked ones out, one line for those it holds, that file-level code has no caller when it lists such a user
    /// past the first level, and [`CHANGED_LINE`] when it marks a file [`CHANGED`]; nothing when it holds none.
    fn legend(&self, answer: &mut String) {
        let held: Vec<&str> = (MARKS.iter().enumerate())
            .filter(|(at, _)| self.marks & (1 << at) != 0)
            .map(|(_, (_, _, said))| *said)
            .collect();
        if !held.is_empty() {
            answer.push('\n');
            answer.push_str(&held.join("; "));
            answer.push_str("; unmarked bound exactly, and exact: true lists those alone");
        }
        if self.closure {
            answer.push_str(
                "\na closure runs when it is called, not necessarily when the definition that holds it runs",
            );
        }
        if self.file_level {
            answer.push_str(
                "\nfile-level code has no caller, so a walk ends at its file, where the chain starts",
            );
        }
        if self.changed {
            answer.push('\n');
            answer.push_str(CHANGED_LINE);
        }
    }
}

/// The files whose lines the answer shows, each read once, when its first row is written.
struct Texts<'i> {
    index: &'i Index,
    read: HashMap<String, Text>,
}

/// A file's bytes and the offset each of its lines starts at, so a row finds its line without a scan, both empty for a
/// file that cannot be read, and whether it changed since indexed: it cannot be read, or it is not as the index read
/// it, so the lines the graph recorded may have moved.
struct Text {
    bytes: Vec<u8>,
    starts: Vec<usize>,
    changed: bool,
}

/// The bytes of the file at `path`, and a stat of the same open file after the read.
fn read(path: &Path) -> io::Result<(Vec<u8>, Metadata)> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    #[expect(
        clippy::verbose_file_reads,
        reason = "the stat takes the handle that the read took"
    )]
    file.read_to_end(&mut bytes)?;
    Ok((bytes, file.metadata()?))
}

impl<'i> Texts<'i> {
    fn new(index: &'i Index) -> Self {
        Self {
            index,
            read: HashMap::new(),
        }
    }

    /// The text of `file`, read on the first ask.
    fn text(&mut self, file: &str) -> &Text {
        if !self.read.contains_key(file) {
            let text = match read(&self.index.root().join(file)) {
                Ok((bytes, now)) => {
                    let changed = self.index.changed_since_read(file, &now);
                    let ends = (bytes.iter().enumerate())
                        .filter_map(|(at, &byte)| (byte == b'\n').then_some(at + 1));
                    let starts = std::iter::once(0).chain(ends).collect();
                    Text {
                        bytes,
                        starts,
                        changed,
                    }
                }
                Err(_) => Text {
                    bytes: Vec::new(),
                    starts: Vec::new(),
                    changed: true,
                },
            };
            self.read.insert(file.to_owned(), text);
        }
        &self.read[file]
    }

    /// Whether `file` changed since indexed, as [`Text`] reads it.
    fn changed(&mut self, file: &str) -> bool {
        self.text(file).changed
    }

    /// Line `line` of `file`, trimmed, its control characters read as spaces, cut at [`LINE_BYTES`]; empty when the
    /// file cannot be read or now ends before it.
    fn line(&mut self, file: &str, line: u32) -> String {
        let Text { bytes, starts, .. } = self.text(file);
        let at = usize::try_from(line.saturating_sub(1)).unwrap_or(usize::MAX);
        let Some(&from) = starts.get(at) else {
            return String::new();
        };
        let to = starts.get(at + 1).map_or(bytes.len(), |next| next - 1);
        let text = String::from_utf8_lossy(&bytes[from..to]);
        let text: String = text
            .trim()
            .chars()
            .map(|at| if at.is_control() { ' ' } else { at })
            .collect();
        if text.len() <= LINE_BYTES {
            return text;
        }
        let mut cut = LINE_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}…", &text[..cut])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_names_the_tier_that_bound_a_loose_site() {
        let marked = |bound| mark(bound).map(|at| MARKS[at].1);

        assert_eq!(marked(confidence::SAME_FILE), None);
        assert_eq!(marked(confidence::PACKAGE), Some(" ~package"));
        assert_eq!(marked(confidence::INCLUDE), Some(" ~import"));
        assert_eq!(marked(confidence::RE_EXPORT), Some(" ~import"));
        assert_eq!(marked(confidence::UNIQUE), Some(" ~unique"));
        assert_eq!(marked(confidence::MADE), Some(" ~macro"));
        assert_eq!(marked(confidence::SAME_DIR), Some(" ~dir"));
        assert_eq!(marked(confidence::PARENT_DIR), Some(" ?"));
        assert_eq!(marked(confidence::FIRST_PARTY), Some(" ?"));
    }

    #[test]
    fn the_legend_of_every_mark_and_a_closure_fits_the_bytes_held_back_for_it() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let index = Index::build(dir.path(), &kartta_fs::BuildOptions::default())
            .expect("an empty directory indexes")
            .index;
        let writer = Writer {
            marks: u8::MAX,
            closure: true,
            file_level: true,
            ..Writer::new(Texts::new(&index))
        };
        let mut answer = String::new();

        writer.legend(&mut answer);

        assert!(answer.len() <= LEGEND_BYTES, "{} bytes", answer.len());
    }

    #[test]
    fn a_cut_list_counts_the_names_it_shows_and_not_the_first_it_turned_away() {
        let names = [
            "a".repeat(NAMED_BYTES - 5),
            "b ~unique".to_owned(),
            "c".to_owned(),
        ];

        let (line, shown) = named_shown(names.into_iter(), NAMED_BYTES);

        assert_eq!(shown, 1);
        assert!(line.ends_with("a and 2 more"), "{line}");
    }

    #[test]
    fn a_file_level_row_with_the_longest_mark_fits_the_bytes_reckoned_for_it() {
        let longest = (MARKS.iter())
            .map(|(_, mark, _)| mark.len())
            .max()
            .unwrap_or(0);
        let text = format!("{}…", "x".repeat(LINE_BYTES));
        let row = format!(
            "{CHANGED}\n  99999: {text}  [first use in file-level code]{}",
            " ".repeat(longest)
        );

        assert!(row.len() <= TOP_LEVEL_ROW_BYTES_MOST, "{} bytes", row.len());
    }
}
