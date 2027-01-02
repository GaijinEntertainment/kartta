//! How a member call binds an extension function, a function declared outside the type it is called on.

use std::cmp::Reverse;

use kartta_lang::{BareExtensions, ExtensionCallers, MemberCalls, MemberExtensions, SymbolKind};

use crate::aliases::split_scope;
use crate::confidence;
use crate::graph::QUALIFIER_SEPARATORS;
use crate::resolution::Miss;
use crate::resolve::{Bound, Call, Cascade, derives};
use crate::scope::has_values;
use crate::stored::{StoredSymbol, SymbolAt};
use crate::strings::Str;

/// What the nearest file to offer an extension function of a call's name offers beside the first.
#[derive(Clone, Copy)]
enum Tie {
    /// Nothing.
    Alone,
    /// Overloads in its own file, told apart by types no call records.
    Overloads,
    /// One in another file as near, which leaves the call ambiguous.
    Apart,
}

impl Tie {
    /// What a file of the same nearness offers beside the first once it offers one more, in the first's own file where
    /// `same_file` holds.
    const fn with(self, same_file: bool) -> Self {
        match self {
            Self::Alone | Self::Overloads if same_file => Self::Overloads,
            _ => Self::Apart,
        }
    }

    /// What a call binds at `tier` where the first is `at`.
    fn bound(self, at: SymbolAt, tier: u8) -> Result<Bound, Miss> {
        match self {
            Self::Alone => Ok((at, tier)),
            Self::Overloads => Ok((at, tier.min(confidence::INCLUDE))),
            Self::Apart => Err(Miss::Ambiguous),
        }
    }
}

/// The type a member call's receiver is a value of, as far as the call shows it.
#[derive(Clone, Copy)]
enum Receiving<'g> {
    /// A class the graph holds.
    Class(SymbolAt),
    /// A type the graph does not hold, by its last name, and whether the call's file names it from the root, so that no
    /// class the graph holds under another path is it.
    Named { name: &'g str, is_rooted: bool },
    /// Any type of this package that the graph does not hold, `java.io.` up to the first name in upper case.
    OfThePackage(&'g str),
    /// The companion object of the class that this receiver names, from the root after a `.`.
    CompanionOf(&'g str),
}

/// An extension function that `class` declares as its member.
struct MemberExtension {
    at: SymbolAt,
    class: SymbolAt,
    /// Whether the value a call is written on is known to be of the type the function extends.
    of_the_value: bool,
}

/// A value in scope where a call is written.
enum InScope {
    /// The value the caller extends, of one of the types its declaration may name; `None` where the graph cannot tell.
    Extended(Option<Vec<SymbolAt>>),
    /// An instance of a class around the caller; `None` where the graph holds no body of that class.
    Around(Option<SymbolAt>),
}

impl InScope {
    /// The types the value may be of; `None` where the graph cannot tell.
    fn types(&self) -> Option<Vec<SymbolAt>> {
        match self {
            Self::Extended(types) => types.clone(),
            Self::Around(class) => class.map(|class| vec![class]),
        }
    }
}

impl Cascade<'_> {
    // constraint: a call with an explicit receiver that no member of the receiver's type answers calls an extension
    // function whose receiver type the receiver's type is a subtype of, the caller's own, its package's or an
    // imported one, Kotlin specification overload-resolution.md:186-208
    /// The extension function a member call binds under [`MemberCalls::MembersOrExtensions`] where no member of its
    /// receiver's type answers it: of the functions of its name that extend a type, the one the caller's file sees
    /// nearest, its own file's at [`confidence::SAME_FILE`], its package's at [`confidence::PACKAGE`] or one it imports
    /// at [`confidence::INCLUDE`], and of one tier from the nearest module, as [`Self::of_the_nearest_module`] says.
    /// The call is [`Miss::Ambiguous`] where several files are as near; of several that one file offers, it binds the
    /// first, at [`confidence::INCLUDE`] at most, as a call binds tied overloads. A receiver whose type the call shows
    /// takes one that extends that type or a type above it; any other, one of any type, as a guess.
    /// A receiver written as the name of a class takes one of the companion object of that class before these, a member
    /// extension of it first.
    /// A receiver no import roots, `Job` where an on-demand import supplies `Job`, shows the one class of that name its
    /// file sees or the graph holds, and where no extension of that class answers, binds as a value of no named type.
    /// Where no extension answers on a value of a type the graph does not hold, one of another such type of its package
    /// does, as a guess, and the call is [`Miss::Ambiguous`] where the file sees only ones of other such types.
    /// Under [`MemberExtensions::OfReceiversInScope`] a member extension of the value's type that a value in scope
    /// offers comes ahead of these, and ahead of `by_name`, what the call binds by its name below
    /// [`confidence::RECEIVER`], at [`confidence::SAME_FILE`], and one the file imports by its path next, at
    /// [`confidence::INCLUDE`]. One of another type, or of any on a value of no named type, comes ahead of `by_name`
    /// and behind an extension of the value's type, at [`confidence::INCLUDE`].
    /// Under [`MemberCalls::MembersOrTypedExtensions`] a method whose first parent names the type it extends is one of
    /// them too, a receiver names its value's type as the file writes it, and a value whose type the extraction cannot
    /// name, or one no extension of its type answers, binds none. Where [`kartta_lang::Conventions::library_types`]
    /// lists the value's type, an extension of a type it converts to answers too, the fewest conversions away first,
    /// unless a method of the type takes as many arguments as the call passes.
    /// A call in a file whose path [`ExtensionCallers`] refuses binds none.
    pub(crate) fn extension(
        &self,
        call: &Call,
        by_name: Option<Bound>,
    ) -> Option<Result<Bound, Miss>> {
        if by_name.is_some_and(|(_, tier)| {
            tier >= confidence::RECEIVER
                || self.conventions.member_extensions == MemberExtensions::ByName
        }) {
            return None;
        }
        let (receiver, typed) = self.extended_receiver(call)?;
        let receiving = self.receiving(call, receiver, typed);
        if typed {
            return receiving
                .and_then(|receiving| self.extension_on(call, Some(receiving), true))
                .filter(Result::is_ok);
        }
        if call.on_a_class {
            let companion = Some(Receiving::CompanionOf(receiver));
            let members = self.member_extensions(call, companion);
            let of_the_companion = self
                .member_extension(call, &members, true)
                .map(Ok)
                .or_else(|| self.extension_on(call, companion, false));
            if of_the_companion.is_some() {
                return of_the_companion;
            }
        }
        let members = self.member_extensions(call, receiving);
        if let Some(bound) = self.member_extension(call, &members, true) {
            return Some(Ok(bound));
        }
        let of_any_type = || self.member_extension(call, &members, false).map(Ok);
        if by_name.is_some() {
            return of_any_type();
        }
        if receiving.is_none() {
            return of_any_type().or_else(|| self.extension_on(call, None, false));
        }
        // constraint: a receiver no import roots finds its class by the last name alone, and the types above a class
        // the graph does not hold are unknown, so no extension of the class so found answering does not show that no
        // extension answers
        let unrooted = !receiver.starts_with(QUALIFIER_SEPARATORS) && !self.is_own_type(receiver);
        let bound = self
            .extension_on(call, receiving, false)
            .or_else(of_any_type)
            .or_else(|| self.extension_of_an_unseen_value(call, &members).map(Ok))
            .or_else(|| {
                unrooted
                    .then(|| self.extension_on(call, None, false))
                    .flatten()
            });
        if bound.is_some() || !matches!(receiving, Some(Receiving::Named { .. })) {
            return bound;
        }
        (receiver.strip_prefix('.'))
            .and_then(|path| self.package_outside(call.file, path))
            .map(Receiving::OfThePackage)
            .and_then(|of_the_package| self.extension_on(call, Some(of_the_package), false))
            .or_else(|| {
                self.may_run_an_extension_of_an_outside_type(call)
                    .then_some(Err(Miss::Ambiguous))
            })
    }

    /// The receiver of `call` where it spells a value that an extension function may be called on, and whether it is
    /// typed as the file writes it, under [`MemberCalls::MembersOrTypedExtensions`]; `None` in a file whose path
    /// [`ExtensionCallers`] refuses.
    fn extended_receiver(&self, call: &Call) -> Option<(&str, bool)> {
        let (typed, calls_extensions) = match self.conventions.member_calls {
            MemberCalls::MembersOrExtensions(ExtensionCallers(calls)) => (false, calls),
            MemberCalls::MembersOrTypedExtensions(ExtensionCallers(calls)) => (true, calls),
            _ => return None,
        };
        let receiver = self.graph.strings.resolve(call.receiver?);
        (calls_extensions(self.graph.strings.resolve(self.graph.file(call.file).path))
            && !self.conventions.base_receivers.contains(&receiver)
            && self.package_named(call).is_none())
        .then_some((receiver, typed))
    }

    /// Whether the file of `call`, one [on a type outside the graph](Self::is_on_an_outside_type), sees an extension
    /// function that the call may run.
    pub(crate) fn may_run_an_extension_of_an_outside_type(&self, call: &Call) -> bool {
        (self.named(call.callee).iter()).any(|&at| self.may_extend_an_outside_type(call, at))
    }

    /// Whether `call` is on a value of a type that the graph does not hold, or on the name of one, under
    /// [`MemberCalls::MembersOrExtensions`].
    pub(crate) fn is_on_an_outside_type(&self, call: &Call) -> bool {
        (self.extended_receiver(call)).is_some_and(|(receiver, typed)| {
            !typed
                && matches!(
                    self.receiving(call, receiver, typed),
                    Some(Receiving::Named { .. })
                )
        })
    }

    // constraint: the types above a type the graph does not hold are unknown, so an extension of another such type may
    // be of its values as well
    /// Whether `at` is an extension function of a type that the graph does not hold, which the file of `call` sees and
    /// which takes its arguments, so that a call on a value of such a type may run it.
    pub(crate) fn may_extend_an_outside_type(&self, call: &Call, at: SymbolAt) -> bool {
        self.type_extended_for(call, at, false)
            .is_some_and(|extended| self.is_outside(at.file, extended))
            && self.extension_seen_from(call.file, at).is_some()
    }

    /// Whether the graph holds neither the type that `written` names in `file` nor the class around it.
    fn is_outside(&self, file: u32, written: Str) -> bool {
        let strings = &self.graph.strings;
        let holds =
            |written| (self.types_meant(file, written)).is_some_and(|held| !held.is_empty());
        let around = split_scope(strings.resolve(written)).0;
        !holds(written)
            && !(around.and_then(|around| strings.get(around))).is_some_and(|around| {
                self.qualified_as(around)
                    .any(|at| derives(self.graph.sym(at).kind))
            })
    }

    // constraint: by the naming convention a package's name starts in lower case and a type's in upper case, and a type
    // an on-demand import supplies is written as one of the file's own package
    /// The package of the type `path`, a name from the root in `file`, with its last `.`; `None` where the file does
    /// not name the package.
    fn package_outside<'p>(&self, file: u32, path: &'p str) -> Option<&'p str> {
        let type_name = path.find(char::is_uppercase)?;
        (!self.may_be_included(file, split_scope(path).0)).then(|| &path[..type_name])
    }

    /// The type that the definition at `at` extends, as its file writes it, where it is an extension function that
    /// takes the arguments `call` passes, a method among them where `methods` holds, and test code only for such.
    fn type_extended_for(&self, call: &Call, at: SymbolAt, methods: bool) -> Option<Str> {
        let symbol = self.graph.sym(at);
        let extended = self.graph.file(at.file).parents_of(at.index).first()?;
        (((symbol.kind == SymbolKind::Function && symbol.owner.is_none())
            || (methods && symbol.kind == SymbolKind::Method))
            && (!symbol.flags.is_test() || self.graph.flags(call.caller_at()).is_test())
            && takes_the_arguments(call, symbol))
        .then_some(extended.written)
    }

    // constraint: a call written on no value runs an extension only on an implicit receiver of its scope, whose type
    // the extension's receiver type is a supertype of, and finds no extension among the functions outside every
    // receiver's scope, Kotlin specification overload-resolution.md:186-208 and :312-324,
    // `FirTowerResolveTask.kt`:398-446 (`runResolverForNoReceiver`) and `TowerLevels.kt`:444-446 of Kotlin 2.4.21
    /// Whether `at` is an extension function that the bare `call` cannot run, under
    /// [`BareExtensions::OfReceiversInScope`]: one of a type that neither a class around the caller nor the type the
    /// caller extends may be, and one of any type where the caller is in no class and extends none. A call on a value
    /// no definition shows runs any, and so does one in a file whose path [`ExtensionCallers`] refuses; any value may
    /// be of a type the graph does not hold.
    pub(crate) fn extends_no_receiver_in_scope(&self, call: &Call, at: SymbolAt) -> bool {
        let BareExtensions::OfReceiversInScope(ExtensionCallers(shown)) =
            self.conventions.bare_extensions
        else {
            return false;
        };
        if call.receiver.is_some()
            || call.on_an_unseen_value
            || !matches!(
                self.graph.sym(at).kind,
                SymbolKind::Function | SymbolKind::Method
            )
        {
            return false;
        }
        let Some(extended) = self.graph.file(at.file).parents_of(at.index).last() else {
            return false;
        };
        if !shown(self.graph.strings.resolve(self.graph.file(call.file).path)) {
            return false;
        }
        let extended =
            (self.types_meant(at.file, extended.written)).filter(|held| !held.is_empty());
        !self
            .receivers_in_scope(call.caller_at())
            .any(|value| match (value.types(), &extended) {
                (Some(types), Some(extended)) => self.lead_to(types, extended) != Some(false),
                _ => true,
            })
    }

    /// The values in scope in the body of `caller`, the innermost first: the one it extends, and an instance of each
    /// class around it.
    fn receivers_in_scope(&self, caller: SymbolAt) -> impl Iterator<Item = InScope> + '_ {
        let symbol = self.graph.sym(caller);
        let is_a_type = has_values(symbol.kind);
        let extended = (self.graph.file(caller.file).parents_of(caller.index).last())
            .filter(|_| !is_a_type)
            .map(|extended| InScope::Extended(self.types_meant(caller.file, extended.written)));
        let class_around = |at: SymbolAt| self.graph.sym(at).owner.map(|_| self.type_around(at));
        let innermost = if is_a_type {
            Some(Some(caller))
        } else {
            class_around(caller)
        };
        let around = std::iter::successors(innermost, move |&class| class_around(class?));
        extended.into_iter().chain(around.map(InScope::Around))
    }

    /// Whether `at` is an extension function that a class declares as its member, which a call on a value reaches
    /// through a value in scope.
    fn is_a_member_extension(&self, at: SymbolAt) -> bool {
        self.conventions.member_extensions != MemberExtensions::ByName
            && self.graph.sym(at).kind == SymbolKind::Method
            && !self.graph.file(at.file).parents_of(at.index).is_empty()
    }

    // constraint: a member extension runs on an instance of its class that is an implicit receiver, Kotlin
    // specification `overload-resolution.md`:58-59, or on an object an import names it out of, `packages.md`:32-34
    /// Whether the member extension at `at` is out of reach of the name of `call`, written on a value: one that the
    /// call's file does not import and, where the call may run on a value no definition shows, one that is neither
    /// exported nor of that file, or is private to a class not around the caller.
    pub(crate) fn is_out_of_a_call_s_name(&self, call: &Call, at: SymbolAt) -> bool {
        call.receiver.is_some()
            && self.is_a_member_extension(at)
            && !(call.on_an_unseen_value
                && self.shows_a_member(call.file, at)
                && !self.is_private_elsewhere(call, at))
            && !self.imports_a_member(call.file, at)
            && matches!(
                self.conventions.member_calls,
                MemberCalls::MembersOrExtensions(ExtensionCallers(calls))
                    if calls(self.graph.strings.resolve(self.graph.file(call.file).path))
            )
    }

    fn shows_a_member(&self, file: u32, at: SymbolAt) -> bool {
        at.file == file || self.graph.sym(at).exported()
    }

    // constraint: code reaches a private member only inside the class that declares it, one of a companion object
    // inside the class around that object, Kotlin specification `declarations.md`:1927-1928 and
    // `FirVisibilityChecker.kt`:319-392 (`canSeePrivateMemberOf`) of Kotlin 2.4.21
    /// Whether the member extension at `at` is private to a class that is not around the caller of `call`.
    fn is_private_elsewhere(&self, call: &Call, at: SymbolAt) -> bool {
        self.is_private(at) && {
            let class = self.type_around(at);
            !(self.receivers_in_scope(call.caller_at()))
                .any(|value| matches!(value, InScope::Around(around) if around == class))
        }
    }

    /// Whether the definition at `at` is private under [`MemberExtensions::OfReceiversInScope`].
    pub(crate) fn is_private(&self, at: SymbolAt) -> bool {
        matches!(
            self.conventions.member_extensions,
            MemberExtensions::OfReceiversInScope(scopes) if (scopes.is_private)(self.signature(at))
        )
    }

    fn signature(&self, at: SymbolAt) -> &str {
        (self.graph.sym(at).signature).map_or("", |text| self.graph.strings.resolve(text))
    }

    /// The member extensions that take the arguments `call` passes on a value of `receiving`, none where a member of
    /// its class answers the call.
    fn member_extensions(
        &self,
        call: &Call,
        receiving: Option<Receiving<'_>>,
    ) -> Vec<MemberExtension> {
        let test = self.graph.flags(call.caller_at()).is_test();
        let members: Vec<MemberExtension> = (self.named(call.callee).iter())
            .filter_map(|&at| {
                let symbol = self.graph.sym(at);
                (self.is_a_member_extension(at)
                    && (test || !symbol.flags.is_test())
                    && takes_the_arguments(call, symbol)
                    && !self.is_private_elsewhere(call, at))
                .then_some(())?;
                let extended = self.graph.file(at.file).parents_of(at.index).first()?;
                Some(MemberExtension {
                    at,
                    class: self.type_around(at)?,
                    of_the_value: receiving.is_some_and(|receiving| {
                        (self.conforms(receiving, extended.written, at.file)).is_some()
                    }),
                })
            })
            .collect();
        match receiving {
            Some(Receiving::Class(class))
                if !members.is_empty()
                    && (self.member_of_an_instance(call, class))
                        .is_some_and(|member| !self.is_a_member_extension(member)) =>
            {
                Vec::new()
            }
            _ => members,
        }
    }

    // constraint: a call on a value looks its name up among the members of the value's type, then among the member
    // extensions of each implicit receiver, the innermost first, and then in the scopes of the file,
    // `FirTowerResolveTask.kt`:358-396 (`runResolverForExpressionReceiver`) of Kotlin 2.4.21
    /// What `call` binds of the `members` whose `of_the_value` is `of_the_value`: one the innermost value in scope to
    /// offer one offers, else one that the call's file imports.
    fn member_extension(
        &self,
        call: &Call,
        members: &[MemberExtension],
        of_the_value: bool,
    ) -> Option<Bound> {
        let members = members
            .iter()
            .filter(|member| member.of_the_value == of_the_value);
        members.clone().next()?;
        let tier = if of_the_value {
            confidence::SAME_FILE
        } else {
            confidence::INCLUDE
        };
        let mut nested = None;
        for value in self.receivers_in_scope(call.caller_at()) {
            let offered = members
                .clone()
                .filter(|member| self.offers(&value, nested, member));
            if let Some((at, tie)) = self.lowest(call.file, offered) {
                return tie.bound(at, tier).ok();
            }
            if let InScope::Around(class) = value {
                nested = class;
            }
        }
        let imported = members.filter(|member| self.imports_a_member(call.file, member.at));
        let (at, tie) = self.lowest(call.file, imported)?;
        tie.bound(at, confidence::INCLUDE).ok()
    }

    /// The one member extension of the value's type that `call` reaches where it may run on a value no definition
    /// shows, as a guess.
    fn extension_of_an_unseen_value(
        &self,
        call: &Call,
        members: &[MemberExtension],
    ) -> Option<Bound> {
        let shown = members.iter().filter(|member| {
            call.on_an_unseen_value
                && member.of_the_value
                && self.shows_a_member(call.file, member.at)
        });
        only(shown.map(|member| member.at)).map(|at| (at, confidence::FIRST_PARTY))
    }

    // constraint: the companion objects of a class and of its superclasses are implicit receivers in the class, and no
    // interface's is one below it, Kotlin specification `overload-resolution.md`:41-44 and `scoping.md`:88-96
    /// Whether `value`, around the class `nested` that holds the caller, declares or inherits `member`.
    fn offers(&self, value: &InScope, nested: Option<SymbolAt>, member: &MemberExtension) -> bool {
        let holder = self.graph.sym(member.class);
        let of_the_companion = self.is_of_a_companion(member.at, member.class);
        let in_scope = match *value {
            InScope::Extended(_) => !of_the_companion,
            InScope::Around(class) if of_the_companion => {
                holder.kind != SymbolKind::Interface || class == Some(member.class)
            }
            InScope::Around(class) => nested
                .zip(class)
                .is_none_or(|(nested, class)| self.has_an_instance_of(class, nested)),
        };
        in_scope
            && (value.types())
                .is_some_and(|types| self.lead_to(types, &[member.class]) == Some(true))
    }

    /// Whether the code of the class `nested` has an instance in scope of `around`, the class around it, as
    /// [`MemberExtensions::OfReceiversInScope`] says; never under another convention.
    pub(crate) fn has_an_instance_of(&self, around: SymbolAt, nested: SymbolAt) -> bool {
        matches!(
            self.conventions.member_extensions,
            MemberExtensions::OfReceiversInScope(scopes)
                if (scopes.has_the_outer_instance)(self.signature(nested), self.signature(around))
        )
    }

    /// The one of `offered` that a class below those of the others declares, else the one `file` sees nearest, and what
    /// is offered beside it.
    fn lowest<'m>(
        &self,
        file: u32,
        offered: impl Iterator<Item = &'m MemberExtension>,
    ) -> Option<(SymbolAt, Tie)> {
        let is_below = |one: &MemberExtension, other: &MemberExtension| {
            self.has_located_ancestor(one.class, self.graph.sym(other.class).qualified_name)
        };
        let seen = |one: &MemberExtension| self.extension_seen_from(file, one.at);
        let (lowest, tie) =
            offered
                .map(|one| (one, Tie::Alone))
                .reduce(|(lowest, tie), (one, _)| {
                    if one.class == lowest.class {
                        (lowest, tie.with(true))
                    } else if is_below(one, lowest) {
                        (one, Tie::Alone)
                    } else if is_below(lowest, one) || seen(lowest) > seen(one) {
                        (lowest, tie)
                    } else if seen(one) > seen(lowest) {
                        (one, Tie::Alone)
                    } else {
                        (lowest, tie.with(false))
                    }
                })?;
        Some((lowest.at, tie))
    }

    /// The extension function `call` binds on a value of `receiving`, or of a type it does not show, a method that
    /// extends a type among them where `methods` holds.
    fn extension_on(
        &self,
        call: &Call,
        receiving: Option<Receiving<'_>>,
        methods: bool,
    ) -> Option<Result<Bound, Miss>> {
        let candidates = self.named(call.callee).iter().filter_map(|&at| {
            let extended = self.type_extended_for(call, at, methods)?;
            let distance = match receiving {
                Some(receiving) => self.conforms(receiving, extended, at.file)?,
                None => 0,
            };
            Some((at, distance))
        });
        let mut taken = None;
        let mut best = None;
        let mut offered = Vec::new();
        for (at, distance) in candidates {
            let shadowed = distance > 0
                && *taken.get_or_insert_with(|| {
                    receiving.is_some_and(|receiving| self.library_takes(call, receiving))
                });
            let Some(tier) = (!shadowed)
                .then(|| self.extension_seen_from(call.file, at))
                .flatten()
            else {
                continue;
            };
            // constraint: the extensions that imports name are an earlier set than those of a package imported whole,
            // whatever type each extends, Kotlin specification `overload-resolution.md`:205-219
            let rank = Some((
                tier,
                self.imports_a_member(call.file, at),
                Reverse(distance),
            ));
            if rank > best {
                best = rank;
                offered.clear();
            }
            if rank == best {
                offered.push(at);
            }
        }
        let (tier, is_named, _) = best?;
        // constraint: the types above one the graph does not hold are unknown, so an extension that an import names may
        // take the value, and then comes before the one of a package imported whole
        if tier == confidence::INCLUDE
            && !is_named
            && matches!(receiving, Some(Receiving::Named { .. }))
            && (self.named(call.callee).iter()).any(|&at| {
                self.imports_a_member(call.file, at) && self.may_extend_an_outside_type(call, at)
            })
        {
            return Some(Err(Miss::Ambiguous));
        }
        if !methods {
            offered = self.of_the_nearest_module(call.file, offered);
        }
        let (&at, others) = offered.split_first()?;
        let tie = (others.iter()).fold(Tie::Alone, |tie, other| tie.with(other.file == at.file));
        let is_known = !matches!(receiving, None | Some(Receiving::OfThePackage(_)));
        let tier = if is_known {
            tier
        } else {
            confidence::FIRST_PARTY
        };
        Some(tie.bound(at, tier))
    }

    /// The type of the value the receiver spells: the class of the caller's own receiver, and the class a
    /// receiver written from the root names, or that class's last name where the graph does not hold it or the receiver
    /// is written as an on-demand import may supply it, or, where the receiver is `typed` as the file writes it, the
    /// class of its name nearest the call, else its last name; `None` for a value whose type the extraction cannot
    /// name.
    fn receiving<'r>(
        &'r self,
        call: &Call,
        receiver: &'r str,
        typed: bool,
    ) -> Option<Receiving<'r>> {
        if self.is_own_type(receiver) {
            return self.own_class(call.caller_at()).map(Receiving::Class);
        }
        if typed && !receiver.is_empty() {
            return Some(self.receiver_class(call, call.receiver?).map_or_else(
                || Receiving::Named {
                    name: receiver.rsplit('.').next().unwrap_or(receiver),
                    is_rooted: false,
                },
                Receiving::Class,
            ));
        }
        let Some(rooted) = receiver.strip_prefix(QUALIFIER_SEPARATORS) else {
            let name = last_type_name(receiver)?;
            return self.type_named(call.file, name);
        };
        Some(self.class_from_the_root(call, call.receiver?).map_or_else(
            || Receiving::Named {
                name: rooted.rsplit('.').next().unwrap_or(rooted),
                is_rooted: true,
            },
            Receiving::Class,
        ))
    }

    // constraint: `this` in the body of an extension names the value it extends, Kotlin specification
    // `overload-resolution.md`:33 and :54-55
    /// The class of the value the caller's own receiver names in the code of `caller`: the one it extends, else its
    /// own; `None` for a type the graph does not hold.
    fn own_class(&self, caller: SymbolAt) -> Option<SymbolAt> {
        let extended = (self
            .graph
            .file(caller.file)
            .parents_of(caller.index)
            .first())
        .filter(|_| !has_values(self.graph.sym(caller).kind));
        let Some(extended) = extended else {
            return self.class_of(caller);
        };
        let extended = self.unaliased_path(caller.file, extended.written);
        only((self.qualified_as(extended)).filter(|&at| derives(self.graph.sym(at).kind)))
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
                .filter(|&at| at.file == file || !self.is_private(at))
        };
        if held().next().is_none() {
            return Some(Receiving::Named {
                name,
                is_rooted: false,
            });
        }
        only(held().filter(|&at| self.extension_seen_from(file, at).is_some()))
            .or_else(|| only(held()))
            .map(Receiving::Class)
    }

    // constraint: a library's generic type may derive from the type of its name with no type parameters, as
    // `Task<TResult>` derives from `Task`, and the graph holds no library type's bases
    // constraint: of the extension methods one scope offers, a call binds the one whose `this` parameter's type the
    // value converts to best, its own type ahead of a type it converts to and that type ahead of the types above it, C#
    // standard `expressions.md` 12.6.4.5 and 12.6.4.7
    // constraint: a type of its name that the extension's namespace declares or imports hides a library type, C#
    // standard `basic-concepts.md` 7.7.1
    /// How far a value of `receiving` is from the type `extended` names from the root, `None` where it is not of it: 0
    /// for that class, a class that derives from it, or a type the graph does not hold of its last name, a generic one
    /// also by that name without its count of type parameters, `` Task`1 `` as `Task`; the count of conversions
    /// that take a library type there, as [`kartta_lang::Conventions::library_types`] lists them; and the most for the
    /// top type, which every value converts to. The conversions and the top type count only where `file`, which writes
    /// the extension, sees no type of the last name, and a class the graph holds under that name is told apart from its
    /// namesakes.
    fn conforms(&self, receiving: Receiving<'_>, extended: Str, file: u32) -> Option<u8> {
        let strings = &self.graph.strings;
        let extended = self.unaliased_path(file, extended);
        let written = strings.resolve(extended);
        let last = written.rsplit('.').next().unwrap_or(written);
        let listed = || !self.sees_type(file, last);
        if (self.conventions.library_types).is_some_and(|library| library.top == last) && listed() {
            return Some(u8::MAX);
        }
        let mut held = (self.qualified_as(extended))
            .filter(|&at| derives(self.graph.sym(at).kind))
            .peekable();
        if held.peek().is_some() {
            match receiving {
                Receiving::Class(class) => {
                    return (held.any(|ty| ty == class)
                        || self.has_located_ancestor(class, extended))
                    .then_some(0);
                }
                Receiving::Named {
                    is_rooted: false, ..
                } => {}
                _ => return None,
            }
        }
        match receiving {
            // constraint: a class declares one companion object, whose members the graph holds as the class's own, so
            // a type under the class that the graph does not hold is that object, Kotlin specification
            // `declarations.md`, "Class declaration"
            Receiving::CompanionOf(class) => (written.rsplit_once('.'))
                .is_some_and(|(owner, _)| {
                    class.strip_prefix('.').map_or_else(
                        || {
                            (owner.strip_suffix(class))
                                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
                        },
                        |rooted| rooted == owner,
                    )
                })
                .then_some(0),
            Receiving::OfThePackage(package) => (self.package_outside(file, written))
                .is_some_and(|other| other == package)
                .then_some(0)
                .filter(|_| self.is_outside(file, extended)),
            Receiving::Named { name, .. } => (name == last || name.split('`').next() == Some(last))
                .then_some(0)
                .or_else(|| {
                    listed()
                        .then(|| self.library_converts(name, last))
                        .flatten()
                }),
            Receiving::Class(class) => (strings.resolve(self.graph.sym(class).name) == last
                || strings
                    .get(last)
                    .is_some_and(|last| self.has_ancestor(class, last)))
            .then_some(0),
        }
    }

    /// Whether `file` sees a type of the name `name` the graph holds, in itself, its package or a file it includes.
    fn sees_type(&self, file: u32, name: &str) -> bool {
        (self.graph.strings.get(name)).is_some_and(|name| {
            (self.named(name).iter()).any(|&at| {
                derives(self.graph.sym(at).kind) && self.extension_seen_from(file, at).is_some()
            })
        })
    }

    // constraint: a call binds an extension method only where no method the value's type declares or inherits, those of
    // `object` among them, takes it, C# standard `expressions.md` 12.5.1 and 12.8.10.2; the table lists one version of
    // the library, and an extension of the value's own type that repeats a method of it stands in for that method on a
    // target whose library lacks it, so the methods answer ahead of an extension found through a conversion alone; C#
    // applies a static method only to a call through its type and an extension only to one on a value, `expressions.md`
    // 12.6.4.2, and a call does not record which of them its receiver names, so a static method answers as well
    /// Whether a method of the called name that the library type the receiver is a value of or names declares or
    /// inherits, or the top type declares, takes as many arguments as `call` passes, as
    /// [`kartta_lang::Conventions::library_types`] lists them.
    fn library_takes(&self, call: &Call, receiving: Receiving<'_>) -> bool {
        let Some(library) = self.conventions.library_types else {
            return false;
        };
        let name = self.graph.strings.resolve(call.callee);
        let passed = call.arguments.saturating_sub(1);
        let mut pending = vec![library.top];
        if let Receiving::Named { name: named, .. } = receiving {
            pending.push(named);
        }
        let mut seen = Vec::new();
        while let Some(held) = pending.pop() {
            let Some(ty) = library.get(held).filter(|_| !seen.contains(&held)) else {
                continue;
            };
            seen.push(held);
            let first = ty.methods.partition_point(|&(method, ..)| method < name);
            if ty.methods[first..]
                .iter()
                .take_while(|&&(method, ..)| method == name)
                .any(|&(_, fewest, most)| (fewest..=most).contains(&passed))
            {
                return true;
            }
            pending.extend_from_slice(ty.inherits);
        }
        false
    }

    /// How many conversions take a value of the library type `name` to the type of the last name `extended`, through
    /// the types it inherits and converts to, as [`kartta_lang::Conventions::library_types`] lists them; `None` where
    /// none do.
    pub(crate) fn library_converts(&self, name: &str, extended: &str) -> Option<u8> {
        let library = self.conventions.library_types?;
        let mut reached = vec![(name, 0_u8)];
        let mut next = 0;
        while let Some(&(held, conversions)) = reached.get(next) {
            next += 1;
            let conversions = conversions.saturating_add(1);
            let above = (library.get(held).into_iter())
                .flat_map(|ty| ty.inherits.iter().chain(ty.converts_to).copied());
            if above.clone().any(|ty| ty == extended) {
                return Some(conversions);
            }
            for ty in above {
                let is_new = reached.iter().all(|&(seen, _)| seen != ty);
                reached.extend(is_new.then_some((ty, conversions)));
            }
        }
        None
    }

    // constraint: a private declaration at the top level of a file is visible inside that file alone, Kotlin
    // specification `declarations.md`, "Declaration visibility"
    /// How near `file` sees the definition at `at`: in itself, in another file of its package, or in a file it
    /// includes, or for a function where [`FreeFunctions`](kartta_lang::FreeFunctions) are `Imported`, in any file it
    /// imports the function from; `None` for a private one of another file.
    pub(crate) fn extension_seen_from(&self, file: u32, at: SymbolAt) -> Option<u8> {
        let package = |slot: u32| self.graph.file(slot).package;
        if at.file == file {
            Some(confidence::SAME_FILE)
        } else if self.is_private(at) {
            None
        } else if package(file).is_some() && package(file) == package(at.file) {
            Some(confidence::PACKAGE)
        } else {
            (self.imports_function(file, at))
                .unwrap_or_else(|| self.includes(file).contains(&at.file))
                .then_some(confidence::INCLUDE)
        }
    }
}

/// The one item of `items`, or `None` for none or several.
pub(crate) fn only(mut items: impl Iterator<Item = SymbolAt>) -> Option<SymbolAt> {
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
