//! Which definition of its file a call means where the file writes a `#define` of the called name.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;

use kartta_lang::{CallRef, FILE_SCOPE, LocalCall, RawExtraction, SymbolId, SymbolKind};

use crate::copy::Directive;

enum Event {
    Directive(Directive),
    Definition(SymbolId),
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
pub(crate) fn bind(
    raw: &mut RawExtraction,
    source: &[u8],
    directives: impl Iterator<Item = (u32, Directive)>,
    pasted: &[RangeInclusive<u32>],
) {
    let macros: HashSet<&str> = (raw.symbols.iter())
        .filter(|symbol| symbol.kind == SymbolKind::Macro)
        .map(|symbol| symbol.name.as_str())
        .collect();
    if macros.is_empty() {
        return;
    }

    let definitions = (raw.symbols.iter().zip(0..))
        .filter(|(symbol, _)| matches!(symbol.kind, SymbolKind::Macro | SymbolKind::Function))
        .filter(|(symbol, _)| macros.contains(symbol.name.as_str()))
        .map(|(symbol, id)| (symbol.line, Event::Definition(SymbolId(id))));
    let calls = (raw.calls.iter().enumerate())
        .filter(|(_, call)| call.receiver.is_none())
        .filter(|(_, call)| macros.contains(call.callee.as_str()))
        .map(|(at, call)| (call.line, Event::Call(at)));
    let mut events: Vec<(u32, Event)> = directives
        .map(|(line, directive)| (line, Event::Directive(directive)))
        .chain(definitions)
        .chain(calls)
        .collect();
    events.sort_by_key(|&(line, _)| line);

    let mut met = Met::default();
    let mut meant = HashMap::new();
    for (line, event) in events {
        match event {
            Event::Directive(Directive::Undefines(name)) => {
                (met.reaching).push((line, String::from_utf8_lossy(&source[name]), None));
            }
            Event::Directive(Directive::Opens) => met.opens(),
            Event::Directive(Directive::Branches) => met.branches(),
            Event::Directive(Directive::Closes) => met.closes(),
            Event::Definition(id) => {
                let symbol = &raw.symbols[id.0 as usize];
                let definition = (id, symbol.kind == SymbolKind::Macro);
                (met.reaching).push((line, Cow::Borrowed(&symbol.name), Some(definition)));
            }
            Event::Call(at) => {
                let call = &raw.calls[at];
                let name = &call.callee;
                let pasted = pasted.iter().find(|lines| lines.contains(&line));
                let is_read = |line| pasted.is_none_or(|lines| lines.contains(&line));
                let definition = met.in_force(call, is_read);
                let by_a_text = (raw.symbols.get(call.site_of.0 as usize))
                    .is_some_and(|caller| caller.kind == SymbolKind::Macro);
                let holds_others = || {
                    (raw.symbols.iter())
                        .filter(|symbol| symbol.name == *name)
                        .any(|symbol| !is_read(symbol.line) || (by_a_text && symbol.line > line))
                };
                if definition.is_some() || !holds_others() {
                    meant.insert(at, definition);
                }
            }
        }
    }

    let mut at = 0..;
    raw.calls.retain_mut(|call| {
        match at.next().and_then(|at| meant.get(&at)) {
            Some(&Some(id)) if call.site_of != FILE_SCOPE => {
                (raw.local_calls).push(LocalCall::new(call.site_of, id, call.line));
                return false;
            }
            Some(None) => call.binds_apart = true,
            _ => {}
        }
        true
    });
}

/// The line of a name with its definition and whether that is a macro, or with none for an `#undef`.
type Named<'s> = (u32, Cow<'s, str>, Option<(SymbolId, bool)>);

/// The definitions and the `#undef`s above a line.
#[derive(Default)]
struct Met<'s> {
    /// Those that no branch around the line rules out, in the order of the text.
    reaching: Vec<Named<'s>>,
    /// For each open conditional, where its branch starts in `reaching`, and what its earlier branches hold.
    conditionals: Vec<(usize, Vec<Named<'s>>)>,
}

impl Met<'_> {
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

    /// The nearest definition of the name of `call` on a line that `is_read`, of the macros only one above the line of
    /// the call and past the last `#undef` of the name, and never the caller, as HLSL has no recursion.
    fn in_force(&self, call: &CallRef, is_read: impl Fn(u32) -> bool) -> Option<SymbolId> {
        let mut undefined = false;
        (self.reaching.iter().rev())
            .filter(|(line, met, _)| *met == call.callee && is_read(*line))
            .find_map(|&(line, _, definition)| {
                undefined |= definition.is_none();
                let (id, is_macro) = definition?;
                let in_force = !is_macro || (line < call.line && !undefined);
                (id != call.site_of && in_force).then_some(id)
            })
    }
}
