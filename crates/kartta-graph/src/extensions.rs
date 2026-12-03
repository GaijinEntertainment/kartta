//! How a member call binds an extension function, a function declared outside the type it is called on.

use kartta_lang::{ExtensionCallers, MemberCalls, SymbolKind};

use crate::confidence;
use crate::graph::QUALIFIER_SEPARATORS;
use crate::resolve::{Bound, Call, Cascade, derives};
use crate::stored::{StoredSymbol, SymbolAt};
use crate::strings::Str;

/// What the nearest file to offer an extension function of a call's name offers beside the first.
#[derive(Clone, Copy)]
enum Tie {
    /// Nothing.
    Alone,
    /// Overloads in its own file, told apart by types no call records.
    Overloads,
    /// One in another file of that nearness.
    Apart,
}

/// The type a member call's receiver is a value of, as far as the call shows it.
#[derive(Clone, Copy)]
enum Receiving<'g> {
    /// A class the graph holds.
    Class(SymbolAt),
    /// A type the graph does not hold, by its last name.
    Named(&'g str),
}

impl Cascade<'_> {
    // constraint: a call with an explicit receiver that no member of the receiver's type answers calls an extension
    // function whose receiver type the receiver's type is a subtype of, the caller's own, its package's or an
    // imported one, Kotlin specification overload-resolution.md:186-208
    /// The extension function a member call binds under [`MemberCalls::MembersOrExtensions`] where no member of its
    /// receiver's type answers it: of the functions of its name that extend a type, the one the caller's file sees
    /// nearest, its own file's at [`confidence::SAME_FILE`], its package's at [`confidence::PACKAGE`] or a file it
    /// includes at [`confidence::INCLUDE`], and nothing where files of that nearness offer several; of several that
    /// one file offers, the first, at [`confidence::INCLUDE`] at most, as a call binds tied overloads. A receiver whose
    /// type the call shows takes one that extends that type or a type above it; any other, one of any type, as a guess.
    /// A call in a file whose path [`ExtensionCallers`] refuses binds none.
    pub(crate) fn extension(&self, call: &Call) -> Option<Bound> {
        let MemberCalls::MembersOrExtensions(ExtensionCallers(calls_extensions)) =
            self.conventions.member_calls
        else {
            return None;
        };
        if !calls_extensions(self.graph.strings.resolve(self.graph.file(call.file).path)) {
            return None;
        }
        let receiver = self.graph.strings.resolve(call.receiver?);
        if self.conventions.base_receivers.contains(&receiver) {
            return None;
        }
        let receiving = self.receiving(call, receiver);
        let test = self.graph.flags(call.caller_at()).is_test();
        let seen = self.named(call.callee).iter().filter_map(|&at| {
            let symbol = self.graph.sym(at);
            let extended = self
                .graph
                .file(at.file)
                .parents_of(at.index)
                .first()?
                .written;
            (symbol.kind == SymbolKind::Function
                && symbol.owner.is_none()
                && (test || !symbol.flags.is_test())
                && takes_the_arguments(call, symbol)
                && receiving.is_none_or(|receiving| self.conforms(receiving, extended)))
            .then(|| self.extension_seen_from(call.file, at))
            .flatten()
            .map(|tier| (tier, at))
        });
        let mut nearest: Option<(u8, SymbolAt, Tie)> = None;
        for (tier, at) in seen {
            nearest = match nearest {
                Some((best, first, Tie::Alone | Tie::Overloads)) if tier == best => Some((
                    best,
                    first,
                    if at.file == first.file {
                        Tie::Overloads
                    } else {
                        Tie::Apart
                    },
                )),
                Some(nearer) if tier <= nearer.0 => Some(nearer),
                _ => Some((tier, at, Tie::Alone)),
            };
        }
        let (tier, at, tie) = nearest?;
        let tier = receiving.map_or(confidence::FIRST_PARTY, |_| tier);
        match tie {
            Tie::Alone => Some((at, tier)),
            Tie::Overloads => Some((at, tier.min(confidence::INCLUDE))),
            Tie::Apart => None,
        }
    }

    /// The type of the value the receiver spells: the caller's own class for its own type's receiver, and the class a
    /// receiver written from the root names, or that class's last name where the graph does not hold it; `None` for a
    /// value whose type the extraction cannot name.
    fn receiving<'r>(&self, call: &Call, receiver: &'r str) -> Option<Receiving<'r>> {
        if (self.conventions.own_type_receivers).is_some_and(|own| own.contains(&receiver)) {
            return self.class_of(call.caller_at()).map(Receiving::Class);
        }
        let rooted = receiver.strip_prefix(QUALIFIER_SEPARATORS)?;
        Some(self.class_from_the_root(call, call.receiver?).map_or_else(
            || Receiving::Named(rooted.rsplit('.').next().unwrap_or(rooted)),
            Receiving::Class,
        ))
    }

    /// Whether a value of `receiving` is of the type `extended` names from the root: of that class, or of a class that
    /// derives from it. A class the graph holds under that name is told apart from its namesakes; any other type, and a
    /// receiver of a type the graph does not hold, compare by the last name.
    fn conforms(&self, receiving: Receiving<'_>, extended: Str) -> bool {
        if let Receiving::Class(class) = receiving {
            let mut held = (self.qualified_as(extended))
                .filter(|&at| derives(self.graph.sym(at).kind))
                .peekable();
            if held.peek().is_some() {
                return held.any(|ty| ty == class) || self.has_located_ancestor(class, extended);
            }
        }
        let strings = &self.graph.strings;
        let extended = strings.resolve(extended);
        let extended = extended.rsplit('.').next().unwrap_or(extended);
        match receiving {
            Receiving::Named(name) => name == extended,
            Receiving::Class(class) => {
                strings.resolve(self.graph.sym(class).name) == extended
                    || strings
                        .get(extended)
                        .is_some_and(|extended| self.has_ancestor(class, extended))
            }
        }
    }

    /// How near `file` sees the function at `at`: in itself, in another file of its package, or in a file it includes.
    fn extension_seen_from(&self, file: u32, at: SymbolAt) -> Option<u8> {
        let package = |slot: u32| self.graph.file(slot).package;
        if at.file == file {
            Some(confidence::SAME_FILE)
        } else if package(file).is_some() && package(file) == package(at.file) {
            Some(confidence::PACKAGE)
        } else {
            self.includes(file)
                .contains(&at.file)
                .then_some(confidence::INCLUDE)
        }
    }
}

// constraint: the receiver an extension function is called on fills its receiver parameter, which its counts leave
// out, and the graph counts the object of a call among its arguments
/// Whether the extension function `symbol` takes the arguments `call` passes besides its receiver.
const fn takes_the_arguments(call: &Call, symbol: &StoredSymbol) -> bool {
    let passed = call.arguments.saturating_sub(1);
    passed >= symbol.fewest_arguments() && passed <= symbol.most_arguments
}
