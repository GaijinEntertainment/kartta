//! The plain lines of the compact `read_definitions`: a section per name, each definition headed by its place and what
//! it is, its source as the file holds it under the file's line numbers, within one budget for the whole answer.

use std::fmt::Write;
use std::io;

use kartta::{Definition, Engine, Source, SymbolKind, UnmatchedKind};

use crate::languages::echo;
use crate::render::{Graphless, NameMiss, Unmatched, UnrecordedDefinitions, span};
use crate::server::SOURCE_LINE_BYTES;
use crate::server::compact::{
    counted, echoed, left_out_line, line_cut_line, push_unrecorded_definitions,
};

/// How many bytes the answer takes at most, the repository line the call opens with, a dropped root's line, the line
/// that ends an answer showing a cut line and the lines on the kinds of definition left out aside: past them the bodies
/// and outlines give up lines in proportion to their size. A client moves a tool result past 50,000 characters out of
/// the agent's context.
pub(super) const ANSWER_BYTES: usize = 40_000;

/// How many bytes a body or an outline takes at most to stay whole when the answer passes [`ANSWER_BYTES`]: a cut of
/// a few lines saves less than the line that counts them costs the reader.
pub(super) const WHOLE_BYTES: usize = 600;

/// How many bytes the place lines of a name's other definitions take at most, past the first: with the cap on names
/// and on places a name, it keeps the lines that always show within [`ANSWER_BYTES`] whatever the paths' length.
const PLACES_BYTES: usize = 2_000;

/// What one name of a call answers.
#[derive(Debug)]
pub(super) enum Section<'a> {
    /// The definitions a name selects.
    Found(Found<'a>),
    /// A name that selects none, and what it names instead.
    Missed(Missed<'a>),
    /// The definitions of a file, in source order.
    Outline {
        file: &'a str,
        family: &'a str,
        definitions: Vec<Definition<'a>>,
    },
    /// A file no code graph answers for, and why.
    Graphless { file: &'a str, why: Graphless<'a> },
    /// The line that answers a name in place of a lookup.
    Line(String),
}

/// A name that selects no definition: as the call wrote it, the file or directory and the line it looks at, and what
/// it names instead.
#[derive(Debug)]
pub(super) struct Missed<'a> {
    pub(super) written: &'a str,
    pub(super) place: Option<String>,
    pub(super) line: Option<u32>,
    pub(super) miss: NameMiss<'a>,
}

/// The definitions a name selects: how many, the nearest shown in full with the text each file holds now, and the
/// next nearest named by their place.
#[derive(Debug)]
pub(super) struct Found<'a> {
    pub(super) written: &'a str,
    pub(super) read_as: Option<String>,
    pub(super) total: usize,
    pub(super) shown: Vec<(&'a str, Definition<'a>)>,
    pub(super) located: Vec<(&'a str, Definition<'a>)>,
    pub(super) sources: Vec<io::Result<Source>>,
}

/// One piece of the answer: lines it shows whole, or a body or an outline that gives up lines when the answer passes
/// [`ANSWER_BYTES`].
#[derive(Debug)]
enum Part {
    Text(String),
    Block(Block),
}

/// Lines that give up their tail to the budget, each with the file line it starts on, and for a body the last line of
/// the definition, which the line that ends a cut body counts to, and the first of its lines cut at
/// [`SOURCE_LINE_BYTES`].
#[derive(Debug)]
struct Block {
    lines: Vec<String>,
    starts: Vec<u32>,
    end: Option<u32>,
    first_cut: Option<usize>,
}

impl Block {
    fn bytes(&self) -> usize {
        self.lines.iter().map(|line| line.len() + 1).sum()
    }

    /// The line that ends this block cut after its first `shown` lines.
    fn cut(&self, shown: usize) -> String {
        let from = self.starts.get(shown).copied().unwrap_or_default();
        self.end.map_or_else(
            || {
                format!(
                    "({} left out, from line {from})",
                    counted(self.lines.len() - shown, "definition", "definitions")
                )
            },
            |end| {
                let left = end.saturating_sub(from) + 1;
                format!(
                    "({} left out: {from}-{end})",
                    counted(left as usize, "line", "lines")
                )
            },
        )
    }
}

/// The answer: the section of each name, then the line that names those a call left out; every body and outline in
/// full while the answer fits [`ANSWER_BYTES`], else each past [`WHOLE_BYTES`], or each when the short ones do not fit
/// either, cut to a share of what the other lines leave, in proportion to its size, and ended by a line that counts
/// what it left out. The other lines always show, bounded by the call's count of names and of places a name lists. An
/// answer that shows a cut line ends with the line that names what shows the rest of it, outside the budget; what the
/// graphs hold no definition of follows it.
pub(super) fn answer(
    engine: &Engine,
    sections: &[Section<'_>],
    languages: Option<&[String]>,
    left_out: &[String],
) -> String {
    let mut parts = Vec::new();
    for section in sections {
        if !parts.is_empty() {
            parts.push(Part::Text(String::new()));
        }
        push_section(&mut parts, section, languages);
    }
    if let Some(line) = left_out_line(left_out, "name", "names") {
        parts.push(Part::Text(String::new()));
        parts.push(Part::Text(line));
    }
    let (mut lines, mut short, mut long) = (0, 0, 0);
    for part in &parts {
        match part {
            Part::Text(text) => lines += text.len() + 1,
            Part::Block(block) if block.bytes() <= WHOLE_BYTES => short += block.bytes(),
            Part::Block(block) => long += block.bytes(),
        }
    }
    let whole = if lines + short + long <= ANSWER_BYTES {
        usize::MAX
    } else if lines + short <= ANSWER_BYTES {
        WHOLE_BYTES
    } else {
        0
    };
    let kept = if whole == WHOLE_BYTES { short } else { 0 };
    let room = ANSWER_BYTES.saturating_sub(lines + kept);
    let shared = (short + long - kept).max(1);
    let mut text = String::new();
    let mut cut = false;
    for part in &parts {
        match part {
            Part::Text(line) => push_line(&mut text, line),
            Part::Block(block) => {
                let share = (block.bytes() > whole).then(|| room * block.bytes() / shared);
                cut |= push_block(&mut text, block, share);
            }
        }
    }
    if cut {
        push_line(&mut text, "");
        push_line(&mut text, &line_cut_line(SOURCE_LINE_BYTES));
    }
    let gaps: Vec<UnrecordedDefinitions<'_>> = (sections.iter())
        .flat_map(|section| unrecorded_definitions(engine, section))
        .collect();
    push_unrecorded_definitions(&mut text, &gaps);
    text
}

fn push_line(text: &mut String, line: &str) {
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(line);
}

/// Writes `block` whole, or within `share` bytes with the line that counts what it left out; whether a line it wrote
/// is cut.
fn push_block(text: &mut String, block: &Block, share: Option<usize>) -> bool {
    let shown = share.map_or(block.lines.len(), |share| {
        let room = share.saturating_sub(block.cut(0).len() + 3);
        let mut used = 0;
        block
            .lines
            .iter()
            .take_while(|line| {
                used += line.len() + 1;
                used <= room
            })
            .count()
    });
    for line in &block.lines[..shown] {
        push_line(text, line);
    }
    if shown < block.lines.len() {
        push_line(text, &block.cut(shown));
    }
    block.first_cut.is_some_and(|first| first < shown)
}

fn push_section(parts: &mut Vec<Part>, section: &Section<'_>, languages: Option<&[String]>) {
    match section {
        Section::Found(found) => push_found(parts, found),
        Section::Missed(missed) => push_missed(parts, missed, languages),
        Section::Outline {
            file,
            family,
            definitions,
        } if definitions.is_empty() => {
            parts.push(Part::Text(format!(
                "== {file} ({family}): no definitions - its language found none in it, or could not parse it"
            )));
        }
        Section::Outline {
            file,
            family,
            definitions,
        } => push_outline(parts, file, family, definitions),
        Section::Graphless { file, why } => {
            parts.push(Part::Text(format!("== {file}: {}", graphless(why))));
        }
        Section::Line(line) => parts.push(Part::Text(line.clone())),
    }
}

fn push_found(parts: &mut Vec<Part>, found: &Found<'_>) {
    let shown = found.shown.len();
    if found.total > 1 || found.read_as.is_some() {
        let read_as = found
            .read_as
            .as_ref()
            .map(|read_as| format!(" (read as {read_as})"))
            .unwrap_or_default();
        let first = if found.total > shown {
            format!(", the first {shown} shown")
        } else {
            String::new()
        };
        parts.push(Part::Text(format!(
            "== {}{read_as}: {}{first}",
            echoed(found.written),
            counted(found.total, "definition", "definitions")
        )));
    }
    for (at, ((family, definition), source)) in found.shown.iter().zip(&found.sources).enumerate() {
        if at > 0 {
            parts.push(Part::Text(String::new()));
        }
        push_definition(parts, family, definition, source);
    }
    if found.located.is_empty() {
        return;
    }
    let others = found.total - shown;
    let mut places = Vec::with_capacity(found.located.len());
    let mut bytes = 0;
    for (family, definition) in &found.located {
        let line = format!("  {}", place(family, definition));
        bytes += line.len() + 1;
        if bytes > PLACES_BYTES && !places.is_empty() {
            break;
        }
        places.push(Part::Text(line));
    }
    let listed = places.len();
    parts.push(Part::Text(String::new()));
    parts.push(Part::Text(if listed < others {
        format!("{listed} of the other {others}:")
    } else {
        format!("the other {others}:")
    }));
    parts.append(&mut places);
}

/// A definition's header, then its source numbered by the file's lines, or why there is none.
fn push_definition(
    parts: &mut Vec<Part>,
    family: &str,
    definition: &Definition<'_>,
    source: &io::Result<Source>,
) {
    let mut header = place(family, definition);
    let source = match source {
        Ok(source) => source,
        Err(error) => {
            parts.push(Part::Text(header));
            parts.push(Part::Text(format!("(cannot read: {error})")));
            return;
        }
    };
    if source.resized {
        header.push_str(
            " - its file changed size since it was indexed, so these lines may have moved",
        );
    }
    parts.push(Part::Text(header));
    if source.text.is_empty() {
        parts.push(Part::Text(format!(
            "(the file now ends before line {})",
            definition.line
        )));
        return;
    }
    if source.first_line > source.doc_line {
        let last = source.first_line - 1;
        parts.push(Part::Text(format!(
            "({} left out: {}-{last})",
            counted((last - source.doc_line + 1) as usize, "line", "lines"),
            source.doc_line
        )));
    }
    let mut cuts = source.cut_lines.iter().peekable();
    let mut block = Block {
        lines: Vec::new(),
        starts: Vec::new(),
        end: Some(
            definition
                .end_line
                .max(source.first_line + source.lines - 1),
        ),
        first_cut: None,
    };
    for (text, number) in source.text.split('\n').zip(source.first_line..) {
        let mut line = format!("{number}\t{text}");
        if let Some(cut) = cuts.next_if(|cut| cut.line == number) {
            let _ = write!(line, " [... omitted {} bytes]", cut.bytes);
            block.first_cut.get_or_insert(block.lines.len());
        }
        block.lines.push(line);
        block.starts.push(number);
    }
    parts.push(Part::Block(block));
}

/// Where a definition is and what it is: `path:start-end (family kind qualified-name)`, with the code it is part of
/// when that is tests, generated or vendored code.
fn place(family: &str, definition: &Definition<'_>) -> String {
    let flags = definition.flags;
    let part = [
        (flags.is_test(), ", test"),
        (flags.is_generated(), ", generated"),
        (flags.is_vendored(), ", vendored"),
    ]
    .into_iter()
    .filter_map(|(held, word)| held.then_some(word))
    .collect::<String>();
    format!(
        "{} ({family} {} {}{part})",
        span(definition),
        definition.kind.label(),
        definition.qualified_name
    )
}

fn push_missed(parts: &mut Vec<Part>, missed: &Missed<'_>, languages: Option<&[String]>) {
    let Missed {
        written,
        place: place_asked,
        line,
        miss,
    } = missed;
    let place_asked = place_asked.as_deref();
    let written = echoed(written);
    let none = languages.map_or_else(
        || "no definition".to_owned(),
        |languages| format!("no definition in {}", echo(languages)),
    );
    let (why, listed, total): (String, Vec<(&str, &Definition<'_>)>, usize) = match &miss.unmatched
    {
        Unmatched::Suggested(suggestions) if suggestions.is_empty() => {
            parts.push(Part::Text(format!(
                "== {written}: {none}, and no name near it"
            )));
            return;
        }
        Unmatched::Suggested(suggestions) => (
            format!("{none}; the nearest names:"),
            suggestions
                .iter()
                .map(|(family, definition)| (*family, definition))
                .collect(),
            suggestions.len(),
        ),
        Unmatched::Named(named) => {
            let total = named.total;
            let why = match named.kind {
                UnmatchedKind::OneEdit => format!(
                    "{none}; {} one edit from it:",
                    counted(total, "name", "names")
                ),
                UnmatchedKind::OutsidePrefix => format!(
                    "{none} under {}; {total} elsewhere:",
                    place_asked.unwrap_or_default()
                ),
                UnmatchedKind::OffLine => format!(
                    "{none} starts on line {} of {}; {total} start elsewhere:",
                    line.unwrap_or_default(),
                    place_asked.unwrap_or_default()
                ),
                _ => format!("{none} is picked; {total} end with this name:"),
            };
            (
                why,
                named
                    .listed
                    .iter()
                    .map(|(family, definition)| (*family, definition))
                    .collect(),
                total,
            )
        }
    };
    parts.push(Part::Text(format!("== {written}: {why}")));
    for (family, definition) in &listed {
        parts.push(Part::Text(format!("  {}", place(family, definition))));
    }
    if total > listed.len() {
        parts.push(Part::Text(format!("  ({} more)", total - listed.len())));
    }
}

/// The outline of a file: one line per definition, its lines, kind, qualified name and signature, the variables and
/// constants inside a function or a method counted and not listed.
fn push_outline(parts: &mut Vec<Part>, file: &str, family: &str, definitions: &[Definition<'_>]) {
    let mut block = Block {
        lines: Vec::new(),
        starts: Vec::new(),
        end: None,
        first_cut: None,
    };
    // The last line of the functions and methods met so far: in source order, a definition that starts at or before
    // it lies inside one of them.
    let mut callables_end = 0;
    let mut locals = 0;
    for definition in definitions {
        if callables_end >= definition.line
            && matches!(definition.kind, SymbolKind::Variable | SymbolKind::Constant)
        {
            locals += 1;
            continue;
        }
        if matches!(definition.kind, SymbolKind::Function | SymbolKind::Method) {
            callables_end = callables_end.max(definition.end_line);
        }
        let lines = if definition.end_line > definition.line {
            format!("{}-{}", definition.line, definition.end_line)
        } else {
            definition.line.to_string()
        };
        let signature = definition
            .signature
            .map(|signature| signature.split_whitespace().collect::<Vec<_>>().join(" "));
        let line = match signature {
            Some(signature) if signature.contains(definition.name) => definition.owner.map_or_else(
                || format!("{lines} {signature}"),
                |owner| format!("{lines} {signature} - in {owner}"),
            ),
            Some(signature) => format!(
                "{lines} {} {}: {signature}",
                definition.kind.label(),
                definition.qualified_name
            ),
            None => format!(
                "{lines} {} {}",
                definition.kind.label(),
                definition.qualified_name
            ),
        };
        block.lines.push(line);
        block.starts.push(definition.line);
    }
    let locals = if locals > 0 {
        format!(
            ", {} inside functions not listed",
            counted(locals, "local", "locals")
        )
    } else {
        String::new()
    };
    parts.push(Part::Text(format!(
        "== {file} ({family}): {}{locals}",
        counted(definitions.len(), "definition", "definitions")
    )));
    parts.push(Part::Block(block));
}

/// The kinds of definition the graphs that `section` answers from hold none of: of an outline, its file's graph, and of
/// a miss, each graph with a file that spells the name.
fn unrecorded_definitions<'a>(
    engine: &'a Engine,
    section: &Section<'a>,
) -> Vec<UnrecordedDefinitions<'a>> {
    match section {
        Section::Outline { file, .. } => (engine.graph_of(file).into_iter())
            .filter_map(|(family, graph)| UnrecordedDefinitions::of(family, graph))
            .collect(),
        Section::Missed(missed) => missed.miss.unrecorded_definitions.clone(),
        _ => Vec::new(),
    }
}

/// Why no code graph answers for a file, in words that name no tool.
fn graphless(why: &Graphless<'_>) -> String {
    match why {
        Graphless::Symlink(symlink) => symlink.resolved.as_ref().map_or_else(
            || "a symlink to nothing the index holds, and no code graph holds a symlink".to_owned(),
            |entry| {
                format!(
                    "a symlink to {}, and no code graph holds a symlink - name the path it points to",
                    entry.path()
                )
            },
        ),
        Graphless::Special => {
            "a socket, a fifo or a device node, which no code graph holds".to_owned()
        }
        Graphless::Unclaimed => {
            "no language kartta reads claims this file, so it has no outline".to_owned()
        }
        Graphless::Unbuilt(language) => {
            format!("the {language} language claims this file, and this index was built without it")
        }
        Graphless::Declined { language, reason } => {
            format!("the {language} language leaves this file out of its graph: {reason}")
        }
        Graphless::Unheld(family) => {
            format!(
                "the {family} graph holds no record of this file: it is binary or could not be read"
            )
        }
    }
}
