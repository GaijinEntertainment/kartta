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
    /// A receiver no import roots, `Job` where an on-demand import supplies `Job`, shows the one class of that name its
    /// file sees or the graph holds, and where no extension of that class answers, binds as a value of no named type.
    /// Under [`MemberCalls::MembersOrTypedExtensions`] a method whose first parent names the type it extends is one of
    /// them too, a receiver names its value's type as the file writes it, and a value whose type the extraction cannot
    /// name, or one no extension of its type answers, binds none.
    /// A call in a file whose path [`ExtensionCallers`] refuses binds none.
    pub(crate) fn extension(&self, call: &Call) -> Option<Bound> {
        let (typed, calls_extensions) = match self.conventions.member_calls {
            MemberCalls::MembersOrExtensions(ExtensionCallers(calls)) => (false, calls),
            MemberCalls::MembersOrTypedExtensions(ExtensionCallers(calls)) => (true, calls),
            _ => return None,
        };
        if !calls_extensions(self.graph.strings.resolve(self.graph.file(call.file).path)) {
            return None;
        }
        let receiver = self.graph.strings.resolve(call.receiver?);
        if self.conventions.base_receivers.contains(&receiver) {
            return None;
        }
        let receiving = self.receiving(call, receiver, typed);
        if typed {
            return receiving.and_then(|receiving| self.extension_on(call, Some(receiving), true));
        }
        // constraint: a receiver no import roots finds its class by the last name alone, and the types above a class
        // the graph does not hold are unknown, so no extension of the class so found answering does not show that no
        // extension answers
        let unrooted = !receiver.starts_with(QUALIFIER_SEPARATORS) && !self.is_own_type(receiver);
        self.extension_on(call, receiving, false).or_else(|| {
            (unrooted && receiving.is_some())
                .then(|| self.extension_on(call, None, false))
                .flatten()
        })
    }

    /// The extension function `call` binds on a value of `receiving`, or of a type it does not show, a method that
    /// extends a type among them where `methods` holds.
    fn extension_on(
        &self,
        call: &Call,
        receiving: Option<Receiving<'_>>,
        methods: bool,
    ) -> Option<Bound> {
        let test = self.graph.flags(call.caller_at()).is_test();
        let seen = self.named(call.callee).iter().filter_map(|&at| {
            let symbol = self.graph.sym(at);
            let extended = self
                .graph
                .file(at.file)
                .parents_of(at.index)
                .first()?
                .written;
            (((symbol.kind == SymbolKind::Function && symbol.owner.is_none())
                || (methods && symbol.kind == SymbolKind::Method))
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
    /// receiver written from the root names, or that class's last name where the graph does not hold it or the receiver
    /// is written as an on-demand import may supply it, or, where the receiver is `typed` as the file writes it, the
    /// class of its name nearest the call, else its last name; `None` for a value whose type the extraction cannot
    /// name.
    fn receiving<'r>(&self, call: &Call, receiver: &'r str, typed: bool) -> Option<Receiving<'r>> {
        if self.is_own_type(receiver) {
            return self.class_of(call.caller_at()).map(Receiving::Class);
        }
        if typed && !receiver.is_empty() {
            return Some(self.receiver_class(call, call.receiver?).map_or_else(
                || Receiving::Named(receiver.rsplit('.').next().unwrap_or(receiver)),
                Receiving::Class,
            ));
        }
        let Some(rooted) = receiver.strip_prefix(QUALIFIER_SEPARATORS) else {
            let name = last_type_name(receiver)?;
            return self.type_named(call.file, name);
        };
        Some(self.class_from_the_root(call, call.receiver?).map_or_else(
            || Receiving::Named(rooted.rsplit('.').next().unwrap_or(rooted)),
            Receiving::Class,
        ))
    }

    fn is_own_type(&self, receiver: &str) -> bool {
        (self.conventions.own_type_receivers).is_some_and(|own| own.contains(&receiver))
    }

    /// The type a receiver of the last name `name` that no import roots is a value of: the one class of that name
    /// `file` sees, in itself, its package or a file it includes, else the one the graph holds, else, where the graph
    /// holds none, the name; `None` where several classes of it may be meant.
    fn type_named<'r>(&self, file: u32, name: &'r str) -> Option<Receiving<'r>> {
        let held = || {
            let named = self
                .graph
                .strings
                .get(name)
                .map_or(&[][..], |name| self.named(name));
            named
                .iter()
                .copied()
                .filter(|&at| derives(self.graph.sym(at).kind))
        };
        if held().next().is_none() {
            return Some(Receiving::Named(name));
        }
        only(held().filter(|&at| self.extension_seen_from(file, at).is_some()))
            .or_else(|| only(held()))
            .map(Receiving::Class)
    }

    // constraint: a library's generic type may derive from the type of its name with no type parameters, as
    // `Task<TResult>` derives from `Task`, and the graph holds no library type's bases
    /// Whether a value of `receiving` is of the type `extended` names from the root: of that class, or of a class that
    /// derives from it. A class the graph holds under that name is told apart from its namesakes; any other type, and a
    /// receiver of a type the graph does not hold, compare by the last name, and a receiver's generic type the graph
    /// does not hold also by that name without its count of type parameters, `` Task`1 `` as `Task`.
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
            Receiving::Named(name) => name == extended || name.split('`').next() == Some(extended),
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

/// The one item of `items`, or `None` for none or several.
fn only(mut items: impl Iterator<Item = SymbolAt>) -> Option<SymbolAt> {
    let one = items.next()?;
    items.next().is_none().then_some(one)
}

/// The last name of the type a receiver written as an on-demand import may supply it spells, `Job` of `Job`; `None` for
/// a value whose type the extraction cannot name, which spells nothing, and for a field it names alone.
fn last_type_name(receiver: &str) -> Option<&str> {
    let written = &receiver[..receiver.find('<').unwrap_or(receiver.len())];
    let last = written.rsplit('.').next().unwrap_or(written);
    (!last.is_empty() && !receiver.starts_with("->")).then_some(last)
}

// constraint: the receiver an extension function is called on fills its receiver parameter, which its counts leave
// out, and the graph counts the object of a call among its arguments
/// Whether the extension function `symbol` takes the arguments `call` passes besides its receiver.
const fn takes_the_arguments(call: &Call, symbol: &StoredSymbol) -> bool {
    let passed = call.arguments.saturating_sub(1);
    passed >= symbol.fewest_arguments() && passed <= symbol.most_arguments
}
