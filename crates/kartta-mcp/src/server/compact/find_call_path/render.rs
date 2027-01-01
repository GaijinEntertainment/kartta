//! The plain lines of the compact `find_call_path`: the chain with each calling line, or how far a miss searched.

use std::fmt::Write;

use kartta::confidence::Certainty;
use kartta::{CallPath, Candidate, Definition, Miss, Reach, Reached, Selector, UnmatchedKind};

use super::{HOPS, PATH_MAX_SYMBOLS};
use crate::render::{NameMiss, Unmatched, kind, span, twin_line};
use crate::server::compact::{counted, push_unrecorded_definitions};

/// How many of the calls a miss could not follow that name several definitions it lists.
const SEVERAL_LISTED: usize = 20;

/// A hop's calling line as its file holds it now, trimmed, with the bytes its cut left out; or why it cannot be shown.
pub(super) type CallLine = Result<(String, usize), String>;

/// The marks a hop's calling line can carry, in the order a line and the legend write them, each with what it means.
const MARKS: [(&str, &str); 5] = [
    (
        "likely",
        "bound by the module layout, to a definition a macro writes, to the overload the argument count leaves, or \
         by a name only one function carries",
    ),
    ("guess", "bound by the name alone"),
    (
        "through",
        "the call binds the named interface, trait or base-class method, or Go field of function type, so another \
         implementation may run",
    ),
    (
        "through outside type",
        "the call is made on a value of the named type, which the graph does not hold, so another implementation may \
         run",
    ),
    (
        "closure",
        "made inside a closure, which runs when it is called, not when the function runs",
    ),
];

/// The answer of the graphs whose ends both select a function, `lines` holding each path's calling lines: a section
/// per graph, named by its family when there are several, then the legend of the marks the lines carry.
pub(super) fn paths(paths: &[(&str, CallPath<'_>)], lines: &[Vec<CallLine>]) -> String {
    let mut answer = String::new();
    let mut used = [false; MARKS.len()];
    for ((family, path), lines) in paths.iter().zip(lines) {
        if !answer.is_empty() {
            answer.push_str("\n\n");
        }
        if paths.len() > 1 {
            let _ = write!(answer, "{family}: ");
        }
        if path.found {
            found(&mut answer, path, lines, &mut used);
        } else {
            missed(&mut answer, path);
        }
        passed_over(
            &mut answer,
            ("from", &path.from),
            (&path.candidates.0, path.passed_over.0),
        );
        passed_over(
            &mut answer,
            ("to", &path.to),
            (&path.candidates.1, path.passed_over.1),
        );
    }
    let legend: Vec<String> = MARKS
        .iter()
        .zip(used)
        .filter(|&(_, used)| used)
        .map(|((mark, meaning), _)| format!("{mark} = {meaning}"))
        .collect();
    if !legend.is_empty() {
        let _ = write!(answer, "\nmarks: {}", legend.join("; "));
    }
    answer
}

/// Writes a chain: its length, then each hop's definition and calling line, then the reached definition.
fn found(
    answer: &mut String,
    path: &CallPath<'_>,
    lines: &[CallLine],
    used: &mut [bool; MARKS.len()],
) {
    if path.hops.is_empty() {
        let _ = write!(
            answer,
            "from and to are one definition: {}",
            place(&path.to)
        );
        return;
    }
    let _ = write!(
        answer,
        "reached in {}:",
        counted(path.hops.len(), "call", "calls")
    );
    for (hop, line) in path.hops.iter().zip(lines) {
        let _ = write!(
            answer,
            "\n{}\n  {}{}",
            place(&hop.symbol),
            hop.line,
            marks(hop, used)
        );
        match line {
            Ok((text, 0)) => {
                let _ = write!(answer, ": {text}");
            }
            Ok((text, cut)) => {
                let _ = write!(answer, ": {text} [... omitted {cut} bytes]");
            }
            Err(why) => {
                let _ = write!(answer, " - {why}");
            }
        }
    }
    let _ = write!(answer, "\n{}", place(&path.to));
}

/// The marks of `hop`'s call, ` [likely, through I.m]`, noting each in `used`; empty for a call bound surely, to the
/// function itself, outside every closure.
fn marks(hop: &Reached<'_>, used: &mut [bool; MARKS.len()]) -> String {
    let through = hop
        .through
        .map(|method| format!("through {}", method.qualified_name));
    let held = [
        (Certainty::of(hop.confidence) == Certainty::Likely).then(|| "likely".to_owned()),
        (Certainty::of(hop.confidence) == Certainty::Guess).then(|| "guess".to_owned()),
        through,
        (hop.through_outside).map(|outside| format!("through outside type {outside}")),
        hop.in_closure.then(|| "closure".to_owned()),
    ];
    let mut written = Vec::new();
    for (at, mark) in held.into_iter().enumerate() {
        if let Some(mark) = mark {
            used[at] = true;
            written.push(mark);
        }
    }
    if written.is_empty() {
        return String::new();
    }
    format!(" [{}]", written.join(", "))
}

/// Writes a miss: the ends searched and the bound, then what stopped the search or how many functions reach `to` and
/// what it passed, then what the walk over `from`'s callees could not follow.
fn missed(answer: &mut String, path: &CallPath<'_>) {
    let _ = write!(
        answer,
        "no chain within {HOPS} calls from {} to {}",
        place(&path.from),
        place(&path.to)
    );
    if path.truncated {
        let _ = write!(
            answer,
            "\nthe search stopped at its cap of {PATH_MAX_SYMBOLS} functions before it covered {HOPS} calls, {} \
             turned away - a chain can still exist",
            counted(path.turned_away, "caller", "callers")
        );
        return;
    }
    let to = path.to.qualified_name;
    let _ = match path.callers {
        Some(0) => write!(answer, "\n{to} has no caller the graph binds"),
        Some(1) => write!(answer, "\n1 function reaches {to} within {HOPS} calls"),
        Some(callers) => write!(
            answer,
            "\n{callers} functions reach {to} within {HOPS} calls"
        ),
        None => Ok(()),
    };
    if path.at_depth_bound > 0 {
        let _ = write!(
            answer,
            "\n{} {HOPS} calls from the reached function were not searched further - a longer chain can pass \
             through them",
            counted(path.at_depth_bound, "caller", "callers")
        );
    }
    match &path.reach {
        Some(reach) => reached(answer, reach, &path.from),
        None => answer.push_str(
            "\nthe graph misses dynamic and unresolved calls, so this does not show that the code holds none",
        ),
    }
}

/// Writes what `from` reaches within [`HOPS`] calls, how many calls along that walk the graph could not follow, and
/// of those it read, the ones that name several definitions and pick none, where a chain it does not hold can pass.
fn reached(answer: &mut String, reach: &Reach<'_>, from: &Definition<'_>) {
    let capped = if reach.truncated {
        format!(", and more past the cap of {PATH_MAX_SYMBOLS}")
    } else {
        String::new()
    };
    if reach.symbols == 0 && reach.unresolved == 0 {
        let _ = write!(answer, "\n{} makes no call", from.qualified_name);
        return;
    }
    let _ = write!(
        answer,
        "\n{} reaches {}{capped} within {HOPS} calls",
        from.qualified_name,
        counted(reach.symbols, "function", "functions")
    );
    if reach.unresolved == 0 {
        if !reach.truncated {
            answer.push_str(", and every call on the way binds a function the graph holds");
        }
        return;
    }
    let read = reach.unbound.len() + reach.undispatched.len();
    let scope = if read < reach.unresolved {
        format!("the first {read}")
    } else {
        "them".to_owned()
    };
    let several: Vec<_> = reach
        .unbound
        .iter()
        .filter(|call| call.miss == Miss::Ambiguous)
        .collect();
    let bind = if reach.unresolved == 1 {
        "binds"
    } else {
        "bind"
    };
    let _ = write!(
        answer,
        "; {} on the way {bind} nothing the graph holds",
        counted(reach.unresolved, "call", "calls")
    );
    if several.is_empty() {
        let _ = write!(
            answer,
            ", and none of {scope} names several definitions it could pick from"
        );
        return;
    }
    let _ = write!(
        answer,
        ", and {} of {scope} {} several definitions and {} none, where a chain can pass:",
        several.len(),
        if several.len() == 1 { "names" } else { "name" },
        if several.len() == 1 { "picks" } else { "pick" },
    );
    for call in several.iter().take(SEVERAL_LISTED) {
        let receiver = call
            .receiver
            .filter(|receiver| !receiver.is_empty())
            .map_or_else(String::new, |receiver| format!("{receiver}."));
        let _ = write!(
            answer,
            "\n  {}:{} {receiver}{}",
            call.caller.file, call.line, call.callee
        );
    }
    if several.len() > SEVERAL_LISTED {
        let _ = write!(answer, "\n  and {} more", several.len() - SEVERAL_LISTED);
    }
}

/// Writes the other definitions an end's name selects, none called more than the one `searched`, with the form that
/// picks one, and the [`twin_line`] of `searched`.
fn passed_over(
    answer: &mut String,
    (end, searched): (&str, &Definition<'_>),
    (listed, passed_over): (&[Candidate<'_>], usize),
) {
    let Some(first) = listed.first() else {
        return;
    };
    let symbol = &first.symbol;
    let _ = write!(
        answer,
        "\n{end} also names {} not searched, none with more callers - pick one as {end}: {}@{}:{}",
        counted(passed_over, "definition", "definitions"),
        symbol.qualified_name,
        symbol.file,
        symbol.line
    );
    for candidate in listed {
        let _ = write!(
            answer,
            "\n  {} ({})",
            place(&candidate.symbol),
            counted(candidate.count, "caller", "callers")
        );
    }
    if let Some(line) = twin_line(searched, listed) {
        let _ = write!(answer, "\n  {line}");
    }
    if passed_over > listed.len() {
        let _ = write!(answer, "\n  and {} more", passed_over - listed.len());
    }
}

/// The answer when both ends select a function, but in different graphs: `selected_in` names the families of each.
pub(super) fn apart(selected_in: &[Vec<&str>; 2]) -> String {
    let [from, to] = selected_in;
    format!(
        "no graph holds both ends: from selects a function in {}, to in {} - a call path runs inside one language's \
         graph; language picks one",
        from.join(", "),
        to.join(", ")
    )
}

/// The answer when an end selects no function: per such end, why, and the definitions its name names instead; then what
/// the graphs whose files spell the name of an end hold no definition of.
pub(super) fn missed_ends(ends: &[(&str, Selector<'_>, NameMiss<'_>)]) -> String {
    let mut answer = String::new();
    for (end, selector, miss) in ends {
        if !answer.is_empty() {
            answer.push('\n');
        }
        let name = selector.name;
        let _ = write!(answer, "{end} {name:?} selects no function: ");
        match &miss.unmatched {
            Unmatched::Named(named) => {
                answer.push_str(&instead(end, selector, named));
                listing(
                    &mut answer,
                    named.listed.iter().map(|(_, definition)| definition),
                    named.total,
                );
            }
            Unmatched::Suggested(suggested) if suggested.is_empty() => {
                answer.push_str("no definition of that name, nor one near it");
            }
            Unmatched::Suggested(suggested) => {
                answer.push_str("no definition of that name - the nearest a search finds:");
                let found = suggested.iter().map(|(_, definition)| definition);
                listing(&mut answer, found, suggested.len());
            }
        }
    }
    push_unrecorded_definitions(
        &mut answer,
        ends.iter()
            .flat_map(|(.., miss)| &miss.unrecorded_definitions),
    );
    answer
}

/// Why an end's name selected none of the definitions `named` counts, and the form that picks one.
fn instead(end: &str, selector: &Selector<'_>, named: &kartta::Unmatched<'_>) -> String {
    let total = named.total;
    let elsewhere = format!(
        "{} elsewhere:",
        counted(total, "definition is", "definitions are")
    );
    match named.kind {
        UnmatchedKind::OneEdit => "no definition of that name - those one edit from it:".to_owned(),
        UnmatchedKind::OtherKind => {
            let held: Vec<String> = named
                .kinds
                .iter()
                .map(|&(held, count)| format!("{} ({count})", kind(held)))
                .collect();
            format!(
                "the name is held only as {} - a call path runs between functions:",
                held.join(", ")
            )
        }
        UnmatchedKind::Several => {
            format!(
                "{total} definitions end with the name and none is picked - name one as {end}: Name@path:line:"
            )
        }
        UnmatchedKind::OffLine => {
            let within = selector
                .path_prefix
                .map_or_else(String::new, |path| format!(" in {path}"));
            format!(
                "none{within} starts on line {} - {elsewhere}",
                selector.line.unwrap_or_default()
            )
        }
        _ => format!(
            "none in {} - {elsewhere}",
            selector.path_prefix.unwrap_or_default()
        ),
    }
}

/// Writes `listed`, a definition a line, and how many of `total` they leave out.
fn listing<'d, 'g: 'd>(
    answer: &mut String,
    listed: impl Iterator<Item = &'d Definition<'g>>,
    total: usize,
) {
    let mut shown = 0;
    for definition in listed {
        let _ = write!(
            answer,
            "\n  {} ({})",
            place(definition),
            kind(definition.kind)
        );
        shown += 1;
    }
    if total > shown {
        let _ = write!(answer, "\n  and {} more", total - shown);
    }
}

/// A definition as a line names it: its span, then its qualified name.
fn place(definition: &Definition<'_>) -> String {
    format!("{} {}", span(definition), definition.qualified_name)
}
