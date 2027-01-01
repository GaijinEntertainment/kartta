//! Which definition of its file a call means where the file writes a `#define` of the called name.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;

use kartta_lang::{CallRef, FILE_SCOPE, LocalCall, RawExtraction, SymbolId, SymbolKind};

use crate::copy::Directive;
use crate::hlsl::names_a_builtin;

enum Event<'s> {
    Names(&'s [u8], Meaning<'s>),
    Conditional(&'s Directive),
    Call(usize),
}

// constraint: the latest `#define` or `#undef` of a name decides whether a macro stands (DXC
// `Lex/PPMacroExpansion.cpp:45-61`, `Lex/PPDirectives.cpp:2343-2377`), and a call expands that macro before the
// compiler looks a function up (`Lex/Preprocessor.cpp:650-660`)
/// Binds each bare call that `source` makes of a macro's name to the nearest definition of the name above it that is in
/// force there, and marks it as [`binds_apart`](kartta_lang::CallRef::binds_apart) where none is.
///
/// `directives` stand on their lines. `pasted` are the lines of each DSHL macro, whose text stands where the macro is
/// expanded: a call there reads the definitions of that text alone, and where none of them is in force but the file
/// holds others, it stays as it is. So does a call in the text of a `#define` where none above it is in force but one
/// stands below it, and a call at file scope, of which the graph keeps the name alone.
///
/// Where a `#define` that [renames](Directive::Renames) the called name is the one in force, the call takes the name
/// that it gives, and means what that name means there; it is left out where HLSL defines that name.
pub(crate) fn bind(
    raw: &mut RawExtraction,
    source: &[u8],
    directives: &[(u32, Directive)],
    pasted: &[RangeInclusive<u32>],
) {
    let mut meant = meant(raw, source, directives, pasted);
    let mut at = 0..;
    raw.calls.retain_mut(|call| {
        let Some(meant) = at.next().and_then(|at| meant.remove(&at)) else {
            return true;
        };
        if let Some(id) = meant.definition
            && call.site_of != FILE_SCOPE
        {
            (raw.local_calls).push(LocalCall::new(call.site_of, id, call.line));
            return false;
        }
        call.binds_apart = meant.binds_apart;
        if let Some(name) = meant.renamed {
            call.callee = name;
        }
        !names_a_builtin(&call.callee)
    });
}

/// What a call of a macro's name means.
struct Meant {
    /// The name that a `#define` gives the call, where one in force does.
    renamed: Option<String>,
    /// The definition of its file that is in force.
    definition: Option<SymbolId>,
    binds_apart: bool,
}

/// What each call of a macro's name means, by its place among the calls of `raw`.
fn meant(
    raw: &RawExtraction,
    source: &[u8],
    directives: &[(u32, Directive)],
    pasted: &[RangeInclusive<u32>],
) -> HashMap<usize, Meant> {
    let renamed = directives
        .iter()
        .filter_map(|(_, directive)| match directive {
            Directive::Renames(name, _) => Some(&source[name.clone()]),
            _ => None,
        });
    let macros: HashSet<&[u8]> = (raw.symbols.iter())
        .filter(|symbol| symbol.kind == SymbolKind::Macro)
        .map(|symbol| symbol.name.as_bytes())
        .chain(renamed)
        .collect();
    if macros.is_empty() {
        return HashMap::new();
    }

    let mut met = Met::default();
    let mut meant = HashMap::new();
    for (line, event) in events(raw, source, directives, &macros) {
        match event {
            Event::Names(name, meaning) => met.reaching.push((line, name, meaning)),
            Event::Conditional(Directive::Opens) => met.opens(),
            Event::Conditional(Directive::Branches) => met.branches(),
            Event::Conditional(_) => met.closes(),
            Event::Call(at) => {
                let call = &raw.calls[at];
                let pasted = pasted.iter().find(|lines| lines.contains(&line));
                let is_read = |line| pasted.is_none_or(|lines| lines.contains(&line));
                let (name, definition) = met.followed(call, is_read);
                let by_a_text = (raw.symbols.get(call.site_of.0 as usize))
                    .is_some_and(|caller| caller.kind == SymbolKind::Macro);
                let holds_others = || {
                    (raw.symbols.iter())
                        .filter(|symbol| symbol.name.as_bytes() == name)
                        .any(|symbol| !is_read(symbol.line) || (by_a_text && symbol.line > line))
                };
                let renamed = (name != call.callee.as_bytes())
                    .then(|| String::from_utf8_lossy(name).into_owned());
                let binds_apart = definition.is_none() && macros.contains(name) && !holds_others();
                meant.insert(
                    at,
                    Meant {
                        renamed,
                        definition,
                        binds_apart,
                    },
                );
            }
        }
    }
    meant
}

/// What the lines of `source` say of `macros`, and the calls of them, in the order of the text.
fn events<'s>(
    raw: &'s RawExtraction,
    source: &'s [u8],
    directives: &'s [(u32, Directive)],
    macros: &HashSet<&[u8]>,
) -> Vec<(u32, Event<'s>)> {
    let directives = directives.iter().map(|(line, directive)| {
        let event = match directive {
            Directive::Undefines(name) => Event::Names(&source[name.clone()], Meaning::Undefined),
            Directive::Renames(name, other) => {
                let other = Meaning::Name(&source[other.clone()]);
                Event::Names(&source[name.clone()], other)
            }
            conditional => Event::Conditional(conditional),
        };
        (*line, event)
    });
    let definitions = (raw.symbols.iter().zip(0..))
        .filter(|(symbol, _)| macros.contains(symbol.name.as_bytes()))
        .filter_map(|(symbol, id)| {
            let meaning = match symbol.kind {
                SymbolKind::Macro => Meaning::Macro(SymbolId(id)),
                SymbolKind::Function => Meaning::Function(SymbolId(id)),
                _ => return None,
            };
            Some((symbol.line, Event::Names(symbol.name.as_bytes(), meaning)))
        });
    let calls = (raw.calls.iter().enumerate())
        .filter(|(_, call)| call.receiver.is_none())
        .filter(|(_, call)| macros.contains(call.callee.as_bytes()))
        .map(|(at, call)| (call.line, Event::Call(at)));
    let mut events: Vec<(u32, Event<'_>)> = directives.chain(definitions).chain(calls).collect();
    events.sort_by_key(|&(line, _)| line);
    events
}

/// What a line makes a name mean.
#[derive(Clone, Copy)]
enum Meaning<'s> {
    Macro(SymbolId),
    Function(SymbolId),
    /// The other name that a `#define` puts in its place.
    Name(&'s [u8]),
    /// No macro, past an `#undef`.
    Undefined,
}

/// The line of a name, the name and what the line makes it mean.
type Named<'s> = (u32, &'s [u8], Meaning<'s>);

/// The definitions and the `#undef`s above a line.
#[derive(Default)]
struct Met<'s> {
    /// Those that no branch around the line rules out, in the order of the text.
    reaching: Vec<Named<'s>>,
    /// For each open conditional, where its branch starts in `reaching`, and what its earlier branches hold.
    conditionals: Vec<(usize, Vec<Named<'s>>)>,
}

impl<'s> Met<'s> {
    fn opens(&mut self) {
        self.conditionals.push((self.reaching.len(), Vec::new()));
    }

    fn branches(&mut self) {
        if let Some((start, earlier)) = self.conditionals.last_mut() {
            earlier.extend(self.reaching.drain(*start..));
        }
    }

    fn closes(&mut self) {
        if let Some((start, earlier)) = self.conditionals.pop() {
            self.reaching.splice(start..start, earlier);
        }
    }

    // constraint: the preprocessor expands no macro in its own expansion (DXC `Lex/TokenLexer.cpp:77`)
    /// The name that `call` has past each `#define` that renames it, and the definition in force of that name.
    fn followed(
        &self,
        call: &'s CallRef,
        is_read: impl Fn(u32) -> bool,
    ) -> (&'s [u8], Option<SymbolId>) {
        let mut names = vec![call.callee.as_bytes()];
        loop {
            let definition = match self.in_force(&names, call, &is_read) {
                Some(Meaning::Name(other)) => {
                    names.push(other);
                    continue;
                }
                Some(Meaning::Macro(id) | Meaning::Function(id)) => Some(id),
                _ => None,
            };
            return (names[names.len() - 1], definition);
        }
    }

    /// The nearest meaning at `call` of the last of `names`, each of which a `#define` put in the place of the one
    /// before, on a line that `is_read`: of the `#define`s only one above the line of the call, past the last `#undef`
    /// of the name and not expanded before, and never the caller, as HLSL has no recursion.
    fn in_force(
        &self,
        names: &[&[u8]],
        call: &CallRef,
        is_read: impl Fn(u32) -> bool,
    ) -> Option<Meaning<'s>> {
        let (&name, expanded) = names.split_last()?;
        let mut undefined = expanded.contains(&name);
        (self.reaching.iter().rev())
            .filter(|(line, met, _)| *met == name && is_read(*line))
            .map(|&(line, _, meaning)| (line, meaning))
            .find(|&(line, meaning)| match meaning {
                Meaning::Undefined => {
                    undefined = true;
                    false
                }
                Meaning::Function(id) => id != call.site_of,
                Meaning::Macro(id) => id != call.site_of && line < call.line && !undefined,
                Meaning::Name(_) => !undefined,
            })
            .map(|(_, meaning)| meaning)
    }
}
