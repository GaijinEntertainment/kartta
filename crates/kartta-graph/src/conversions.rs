//! The overload that the types of a call's arguments select, by the conversions its language has between types.

use std::borrow::Cow;

use kartta_lang::arguments::{
    Arguments, Conversion, NULL, Overload, UNKNOWN, constructed_with, construction,
};
use kartta_lang::{ArgumentConversions, IsBelow, SymbolKind};

use crate::resolve::{Call, Cascade, derives};
use crate::stored::SymbolAt;
use crate::strings::Str;

/// The conversions of the language, asked of the types a graph holds.
struct Converting<'c> {
    language: ArgumentConversions,
    is_below: &'c IsBelow<'c>,
}

impl Converting<'_> {
    /// The conversion of an argument, or of a value of the type `from`, to the type `to`.
    fn of(&self, from: &str, to: &str) -> Conversion {
        (self.language.conversion)(from, to, self.is_below)
    }
}

/// How an overload takes a call's arguments.
struct Taken<'t> {
    /// Whether every other overload that takes them is preferred to it.
    is_last: bool,
    /// The type of the parameter each argument meets, a type parameter read as what the arguments make it where they
    /// tell, and the conversion of the argument to it.
    met: Vec<(Cow<'t, str>, Conversion)>,
    /// What prefers it, the greater the better, to another whose parameters are of the same types: whether it declares
    /// no type parameter, how many parameters it has where its last one takes several arguments, or the greatest count
    /// where that one takes one, and whether the call leaves no parameter to its default.
    rank: (bool, usize, bool),
    /// Whether the graph cannot tell that a constraint admits what the arguments make of a type parameter.
    is_doubtful: bool,
}

impl Cascade<'_> {
    // constraint: overload resolution keeps the candidates whose parameters every argument converts to, and runs the
    // one better than each other, C# standard `expressions.md` 12.6.4.1; it takes one a class declares ahead of one it
    // overrides, which counts as a member of the base class, 12.5.1 and 12.8.10.2
    /// The one of `overloads` that the arguments of `call` select: the only one that none of them rules out, else the
    /// one better than each other. `None` where the arguments whose type is known leave several, or rule out all, and
    /// where they leave an override that one of them does not match exactly.
    pub(crate) fn selected_overload(
        &self,
        call: &Call,
        overloads: impl Iterator<Item = SymbolAt>,
    ) -> Option<SymbolAt> {
        let conversions = self.conventions.argument_conversions?;
        let strings = &self.graph.strings;
        let passed = if let Some(types) = call.argument_types {
            Arguments::parse(strings.resolve(types))?
        } else {
            let object = u8::from(call.receiver.is_some());
            Arguments::untyped(usize::from(call.arguments.saturating_sub(object)))
        };
        let receiver = call
            .receiver
            .map_or(UNKNOWN, |receiver| strings.resolve(receiver));
        let types: Vec<Cow<'_, str>> = std::iter::once(Cow::Borrowed(receiver))
            .chain((passed.types.iter()).map(|&argument| self.of_a_member(conversions, argument)))
            .collect();
        let types: Vec<&str> = types.iter().map(AsRef::as_ref).collect();
        let is_below = |one: &str, other: &str| self.is_below(conversions, one, other);
        let convert = Converting {
            language: conversions,
            is_below: &is_below,
        };
        let takes: Vec<(SymbolAt, Option<Taken<'_>>)> = overloads
            .filter_map(|at| {
                let Some(written) = self.graph.file(at.file).parameter_types(at.index) else {
                    return Some((at, None));
                };
                let taking = Overload::parse(strings.resolve(written));
                let takes_the_object = (taking.parameters.first())
                    .is_some_and(|first| first.extended && !self.passes_the_extended(call, at));
                let arguments = &types[usize::from(!takes_the_object)..];
                let passed = (&passed.type_arguments[..], arguments);
                Some((at, Some(taken(passed, &taking, &convert)?)))
            })
            .collect();
        // constraint: an override is a candidate in the place of the method it overrides, beside the other methods of
        // that one's class, C# standard `expressions.md` 12.5.1, which `overloads` need not hold
        let is_settled = |(_, one): &&(SymbolAt, Option<Taken<'_>>)| {
            (one.as_ref()).is_none_or(|one| {
                !one.is_last || one.met.iter().all(|&(_, to)| to == Conversion::Identity)
            })
        };
        let is_best = |at: SymbolAt, one: &Taken<'_>| {
            (takes.iter().filter(|(other, _)| *other != at)).all(|(_, other)| {
                (other.as_ref()).is_some_and(|other| one.is_better(other, &convert))
            })
        };
        let selected = if let [only] = &takes[..] {
            Some(only)
        } else {
            (takes.iter()).find(|(at, one)| one.as_ref().is_some_and(|one| is_best(*at, one)))
        };
        selected.filter(is_settled).map(|&(at, _)| at)
    }

    /// The type of `argument`, where it is one of a member read through the members the graph holds, [`UNKNOWN`] where
    /// they do not tell it.
    fn of_a_member<'a>(&self, conversions: ArgumentConversions, argument: &'a str) -> Cow<'a, str> {
        let mut parts = argument.split('.');
        let first = parts.next().unwrap_or(argument);
        let mut members = parts.peekable();
        if members.peek().is_none() {
            return Cow::Borrowed(argument);
        }
        members
            .try_fold(first.to_owned(), |ty, member| {
                self.member_type(conversions, &ty, member)
            })
            .map_or(Cow::Borrowed(UNKNOWN), Cow::Owned)
    }

    /// The type of the member `member` of a value of the type `of`, or of the type itself: an enumeration for one of
    /// its own, else what the one the type declares or inherits is declared as; `None` where the graph holds none, or
    /// several of several types.
    fn member_type(
        &self,
        conversions: ArgumentConversions,
        of: &str,
        member: &str,
    ) -> Option<String> {
        let strings = &self.graph.strings;
        let name = construction(of.trim_end_matches('?')).0;
        let library = self.conventions.library_types?;
        let bases = (library.get(name)).map_or(&[][..], |listed| listed.inherits);
        if (library.implied.iter())
            .any(|(kind, base)| *kind == SymbolKind::Enum && bases.contains(base))
        {
            return Some(name.to_owned());
        }
        let owner = strings.get(name)?;
        let mut types = (self.named(strings.get(member)?).iter())
            .map(|&at| self.graph.sym(at))
            .filter(|symbol| {
                symbol
                    .owner
                    .is_some_and(|own| self.owner_derives_from(owner, own))
            })
            .filter_map(|symbol| match symbol.kind {
                SymbolKind::EnumVariant => Some(name.to_owned()),
                SymbolKind::Field => {
                    (conversions.member_type)(of, member, strings.resolve(symbol.signature?))
                }
                _ => None,
            });
        let ty = types.next()?;
        types.all(|other| other == ty).then_some(ty)
    }

    /// Whether the type named `one` is the type named `other` or below it, among those the graph holds and those
    /// [`kartta_lang::Conventions::library_types`] lists; `None` where the types above `one` lead out of both and may
    /// lead to `other`, where neither knows `other`, where a conversion that one of the two declares can serve, and
    /// where one of the two names several types.
    fn is_below(&self, conversions: ArgumentConversions, one: &str, other: &str) -> Option<bool> {
        let library = self.conventions.library_types?;
        if other == library.top {
            return Some(true);
        }
        let strings = &self.graph.strings;
        let (own, others) = (strings.get(one), strings.get(other));
        let listed = |name: &str| library.get(name).is_some();
        let types = |name: Option<Str>| {
            (name.into_iter().flat_map(|name| self.named(name)))
                .map(|&at| self.graph.sym(at))
                .filter(|symbol| symbol.kind.is_type())
        };
        let holds = |name: Option<Str>| types(name).next().is_some();
        // constraint: the types of one name derive from types of their own each, which the name does not tell apart
        let is_one = |name: &str| {
            let mut named = (types(strings.get(name)).map(|ty| Some(ty.qualified_name)))
                .chain(listed(name).then_some(None));
            let first = named.next();
            named.all(|ty| Some(ty) == first)
        };
        let is_so = || (is_one(one) && is_one(other)).then_some(true);
        let derives_from = |(own, other)| self.owner_derives_from(own, other);
        if one == other || own.zip(others).is_some_and(derives_from) {
            return is_so();
        }
        let ancestors = own.and_then(|own| self.owner_ancestors(own));
        let above = || ancestors.iter().flat_map(|ancestors| ancestors.owners());
        let outside = || {
            (std::iter::once(one).chain(above().map(|base| strings.resolve(base))))
                .filter(|&base| listed(base) || !holds(strings.get(base)))
                .chain(
                    (library.implied.iter())
                        .filter(|(of, _)| types(own).any(|ty| ty.kind == *of))
                        .map(|&(_, base)| base),
                )
        };
        if outside().any(|base| base == other || self.library_converts(base, other).is_some()) {
            return is_so();
        }
        // constraint: a type of another library derives from none that the repository declares, as it can name none
        let is_apart = holds(own)
            && (library.never_a_base.contains(&other) || holds(others) && !listed(other));
        let is_known = is_apart || outside().all(listed) && (listed(other) || holds(others));
        // constraint: a conversion a type declares converts to that type or from it, C# standard `classes.md` 15.10.4,
        // and serves a value whose type is the one it converts from or below it, to a type that is the one it converts
        // to or above it, `conversions.md` 10.5.4, so of `other` only one to it serves, and of `one` only one from it
        let converts = |owner: Str, to_itself: bool| {
            (self.named(owner).iter())
                .filter(|&&at| derives(self.graph.sym(at).kind))
                .flat_map(|at| &self.graph.file(at.file).symbols)
                .filter(|member| member.owner == Some(owner))
                .filter_map(|member| (conversions.converts_to)(strings.resolve(member.signature?)))
                .any(|target| (target == strings.resolve(owner)) == to_itself)
        };
        let declares_a_conversion = || {
            (above().chain(own)).any(|owner| converts(owner, false))
                || others.is_some_and(|owner| converts(owner, true))
        };
        (is_known && !declares_a_conversion()).then_some(false)
    }
}

impl Taken<'_> {
    // constraint: one overload is better than another where no argument converts better to the other's parameter and
    // one converts better to its own; where every argument meets the same type in both, the one with no type parameters
    // is better, then the one that takes its last parameter whole, then the one with more parameters before it, then
    // the one that leaves none to a default, C# standard `expressions.md` 12.6.4.3
    /// Whether it takes the arguments of a call better than `other` does.
    fn is_better(&self, other: &Self, convert: &Converting<'_>) -> bool {
        if self.is_doubtful || self.met.len() != other.met.len() {
            return false;
        }
        if self.is_last != other.is_last {
            return other.is_last && self.met.iter().all(|&(_, to)| to != Conversion::Unknown);
        }
        let (mut is_better, mut are_alike) = (false, true);
        for ((own, to_own), (others, to_others)) in self.met.iter().zip(&other.met) {
            let is_same = |one: &str, other: &str| convert.of(one, other) == Conversion::Identity;
            if own == others && own != UNKNOWN || is_same(own, others) && is_same(others, own) {
                continue;
            }
            are_alike = false;
            match compared(
                (own.as_ref(), *to_own),
                (others.as_ref(), *to_others),
                convert,
            ) {
                Compared::Better => is_better = true,
                Compared::Neither => {}
                Compared::NotBetter => return false,
            }
        }
        if are_alike {
            self.rank > other.rank
        } else {
            is_better
        }
    }
}

/// The type arguments that a call writes and the types of the arguments that it passes.
type Passed<'c, 't> = (&'c [&'t str], &'c [&'t str]);

/// How an overload of the parameters `written` takes what a call `passed`, `None` where one of its arguments, or their
/// count, rules it out.
fn taken<'t>(
    passed: Passed<'_, 't>,
    written: &Overload<'t>,
    convert: &Converting<'_>,
) -> Option<Taken<'t>> {
    let (parameters, (_, arguments)) = (&written.parameters, passed);
    let variadic = parameters.last().filter(|last| last.variadic);
    let fixed = &parameters[..parameters.len() - usize::from(variadic.is_some())];
    let required = fixed
        .iter()
        .filter(|parameter| !parameter.defaulted)
        .count();
    if arguments.len() < required || (variadic.is_none() && arguments.len() > fixed.len()) {
        return None;
    }
    // constraint: a call whose last argument converts to the array a parameter array is of passes it whole, C# standard
    // `expressions.md` 12.6.4.2
    let (rest, taking) = variadic.map_or((None, usize::MAX), |last| {
        let whole = format!("{}[]", last.ty);
        let conversion = if arguments.len() == parameters.len() {
            convert.of(arguments[fixed.len()], &whole)
        } else {
            Conversion::None
        };
        match conversion {
            Conversion::None => (Some(Cow::Borrowed(last.ty)), parameters.len()),
            _ => (Some(Cow::Owned(whole)), usize::MAX),
        }
    });
    let types = (fixed.iter().map(|parameter| Cow::Borrowed(parameter.ty)))
        .chain(rest.into_iter().cycle())
        .take(arguments.len());
    let made = type_arguments(passed, written, &types, convert)?;
    let is_doubtful = !are_admitted(written, &made, convert)?;
    let met: Option<Vec<_>> = (arguments.iter().zip(types))
        .map(|(argument, ty)| {
            let ty = with_arguments(ty, &made);
            let conversion = convert.of(argument, &ty);
            (conversion != Conversion::None).then_some((ty, conversion))
        })
        .collect();
    Some(Taken {
        is_last: written.is_last,
        met: met?,
        rank: (
            written.type_parameters.is_empty(),
            taking,
            arguments.len() >= fixed.len(),
        ),
        is_doubtful,
    })
}

/// Whether the types that constrain each type parameter of `written` admit what `made` makes it as far as the graph can
/// tell, `None` where one does not.
fn are_admitted(
    written: &Overload<'_>,
    made: &[(&str, Option<&str>)],
    convert: &Converting<'_>,
) -> Option<bool> {
    let mut are_known = true;
    for ((_, constraints), (_, made_of)) in written.type_parameters.iter().zip(made) {
        for constraint in made_of.iter().flat_map(|_| constraints) {
            let constraint = with_arguments(Cow::Borrowed(*constraint), made);
            match convert.of(made_of.unwrap_or(UNKNOWN), &constraint) {
                Conversion::None => return None,
                Conversion::Unknown => are_known = false,
                _ => {}
            }
        }
    }
    Some(are_known)
}

/// What each type parameter of `written` is for a call that passes `passed` where the parameters are of the types
/// `met`: the type argument the call writes, or the one type of the arguments whose parameters it is that the others
/// convert to, or `None` where the types known do not tell. `None` for the whole where no argument can tell one of
/// them, or none of them suits every argument, or the call writes another count of them.
fn type_arguments<'t>(
    (given, arguments): Passed<'_, 't>,
    written: &Overload<'t>,
    met: &(impl Iterator<Item = Cow<'t, str>> + Clone),
    convert: &Converting<'_>,
) -> Option<Vec<(&'t str, Option<&'t str>)>> {
    let names = written.type_parameters.iter().map(|&(name, _)| name);
    if !given.is_empty() {
        return (names.len() == given.len())
            .then(|| names.zip(given.iter().map(|&ty| Some(ty))).collect());
    }
    names
        .map(|name| {
            let mut bounds = Bounds::default();
            for (argument, ty) in arguments.iter().zip(met.clone()) {
                bounds.read(name, &ty, argument);
            }
            if !bounds.is_named {
                return None;
            }
            if bounds.is_unread || bounds.types.is_empty() {
                return Some((name, None));
            }
            let mut is_unsettled = false;
            let one = bounds.types.iter().find(|&&one| {
                bounds.types.iter().all(|&other| {
                    let conversion = convert.of(other, one);
                    is_unsettled |= conversion == Conversion::Unknown;
                    matches!(conversion, Conversion::Identity | Conversion::Implicit)
                })
            });
            (one.is_some() || is_unsettled).then_some((name, one.copied()))
        })
        .collect()
}

/// What the arguments of a call tell of one type parameter.
#[derive(Default)]
struct Bounds<'t> {
    types: Vec<&'t str>,
    /// Whether the type of a parameter that an argument meets names it.
    is_named: bool,
    /// Whether an argument does not tell what its parameter's type makes of it.
    is_unread: bool,
}

impl<'t> Bounds<'t> {
    /// Reads what the type `argument` makes of the type parameter `name` in the place of `ty`.
    fn read(&mut self, name: &str, ty: &str, argument: &'t str) {
        if ty == UNKNOWN {
            (self.is_named, self.is_unread) = (true, true);
            return;
        }
        let ty = unmarked(ty);
        let argument = argument.split_once('=').map_or(argument, |(ty, _)| ty);
        let argument = unmarked(argument);
        if ty.strip_prefix('$') == Some(name) {
            self.is_named = true;
            if is_a_type(argument) {
                self.types.push(argument);
            } else if argument != NULL {
                self.is_unread = true;
            }
            return;
        }
        if !names(ty, name) {
            return;
        }
        if let (Some(ty), Some(argument)) = (ty.strip_suffix("[]"), argument.strip_suffix("[]")) {
            return self.read(name, ty, argument);
        }
        let ((generic, taken), (own, given)) = (construction(ty), construction(argument));
        self.is_named = true;
        if generic != own || taken.is_empty() || given.is_empty() {
            self.is_unread = true;
            return;
        }
        for (ty, argument) in constructed_with(taken).zip(constructed_with(given)) {
            self.read(name, ty, argument);
        }
    }
}

/// `ty` without the word that says how it is passed.
fn unmarked(ty: &str) -> &str {
    ty.rsplit(' ').next().unwrap_or(ty)
}

/// Whether the text of an argument is one of a type.
fn is_a_type(argument: &str) -> bool {
    argument.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$' | '('))
}

/// Whether `ty` names the type parameter `name`.
fn names(ty: &str, name: &str) -> bool {
    ty.split('$').skip(1).any(|rest| {
        rest.strip_prefix(name)
            .is_some_and(|after| !after.starts_with(is_name_char))
    })
}

/// `ty` with the type that `made` makes each type parameter in its place.
fn with_arguments<'t>(ty: Cow<'t, str>, made: &[(&str, Option<&str>)]) -> Cow<'t, str> {
    if !ty.contains('$') {
        return ty;
    }
    let mut parts = ty.split('$');
    let mut read = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c| !is_name_char(c)).unwrap_or(part.len());
        if let Some((_, Some(argument))) = made.iter().find(|(name, _)| *name == &part[..end]) {
            read.push_str(argument);
        } else {
            read.push('$');
            read.push_str(&part[..end]);
        }
        read.push_str(&part[end..]);
    }
    Cow::Owned(read)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// How the conversions of one argument to the types of two parameters compare.
enum Compared {
    Better,
    Neither,
    /// The second is better, or the texts do not tell.
    NotBetter,
}

// constraint: a type that the argument matches exactly is better than one it does not, and of two others the one that
// converts to the other, which does not convert back, or that the language prefers, C# standard `expressions.md`
// 12.6.4.5 and 12.6.4.7
fn compared(
    (own, own_conversion): (&str, Conversion),
    (other, other_conversion): (&str, Conversion),
    convert: &Converting<'_>,
) -> Compared {
    match (own_conversion, other_conversion) {
        (Conversion::Identity, Conversion::Implicit | Conversion::Unknown) if other != UNKNOWN => {
            Compared::Better
        }
        (Conversion::Identity, Conversion::Identity)
        | (Conversion::Implicit, Conversion::Implicit) => {
            match (convert.of(own, other), convert.of(other, own)) {
                (Conversion::Implicit, Conversion::None) => Compared::Better,
                (Conversion::None, Conversion::None) => {
                    if (convert.language.is_preferred)(own, other) {
                        Compared::Better
                    } else if (convert.language.is_preferred)(other, own) {
                        Compared::NotBetter
                    } else {
                        Compared::Neither
                    }
                }
                _ => Compared::NotBetter,
            }
        }
        _ => Compared::NotBetter,
    }
}
