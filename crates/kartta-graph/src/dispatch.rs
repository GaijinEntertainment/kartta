use std::cell::LazyCell;
use std::rc::Rc;

use kartta_lang::{
    BareReceivers, Conventions, DeclaredTypes, Implements, ImplementsMember, NamedMemberCalls,
    SameMethod, SymbolKind, TypeArguments, ValueUses,
};

use crate::confidence;
use crate::graph::Graph;
use crate::implementations::Types;
use crate::resolve::{Call, Cascade};
use crate::scope::fields_spelled;
use crate::stored::{StoredSymbol, SymbolAt, UseReceiver};
use crate::strings::Str;

/// The type a call's receiver names where the call runs on a value of it, as [`declared_class`] reads it: it rules
/// out the classes whose methods no such value runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Declared {
    pub(crate) class: SymbolAt,
    /// The receiver as written, ending in the type arguments it gives `class`, where it gives some.
    pub(crate) arguments: Option<Str>,
}

/// The methods a call may bind and still run one method, or the properties a use may bind and still run one property.
#[derive(Default)]
pub(crate) struct Dispatching {
    /// The members of its name and kind, each once and in path order, that its owner implements or overrides.
    pub(crate) parents: Vec<SymbolAt>,
    /// The types above its owner's class, then that class, where the language reads them.
    lineage: Option<Vec<SymbolAt>>,
}

impl Dispatching {
    /// Whether a call from `caller` bound to `parent` may run the method. From a class that `parent`'s type is or is
    /// above, as the parents read for implementors or the member walk reach it, a call with no `declared` type runs on
    /// that class's own value, or on its base's own member, so it runs the method only where the method's owner is that
    /// class or below it, and a call on a value of a `declared` type runs it wherever that type admits.
    /// From anywhere else it may run on a value of any implementor, unless the caller constructs a class that
    /// `parent`'s type is or is above: then it runs the method only where the method's owner is one of those classes
    /// or above it. A caller that constructs a namesake of the method's owner in the owner's file, as two functions may
    /// hold a class of one name, is read so too. `constructed` lists each class the caller constructs, first, with the
    /// types above it. Before all of these, a call on a value of `declared`, `parent`'s type or a class below it as
    /// [`declared_class`] reads it, runs the method only where the method's owner is that class or below it, or, for an
    /// interface, where a class below the owner is, as [`inherited_below`] reads it, and the types from the owner up do
    /// not give that class other type arguments than the receiver does, as the language's [`TypeArguments`] reads them.
    pub(crate) fn may_run<'g>(
        &self,
        (types, cascade): (&Types<'g>, &Cascade<'g>),
        (caller, parent, declared): (SymbolAt, SymbolAt, Option<Declared>),
        constructed: &LazyCell<Rc<[Vec<SymbolAt>]>, impl FnOnce() -> Rc<[Vec<SymbolAt>]>>,
    ) -> bool {
        let Some(lineage) = &self.lineage else {
            return true;
        };
        if declared.is_some_and(|declared| {
            (!lineage.contains(&declared.class)
                && !lineage.last().is_some_and(|&owner| {
                    inherited_below((types, cascade), (owner, parent), declared.class)
                }))
                || arguments_rule_out((types, cascade), lineage, declared)
        }) {
            return false;
        }
        let base = cascade.class_of(parent);
        if let Some(class) = cascade.class_of(caller) {
            if lineage.contains(&class) {
                return true;
            }
            if base.is_some_and(|above| {
                above == class
                    || types.ancestors(class, caller.file).contains(&above)
                    || cascade.is_above(above, class)
            }) {
                return declared.is_some();
            }
        }
        let (Some(base), Some(owner)) = (base, lineage.last()) else {
            return true;
        };
        constructions_admit(cascade.graph, constructed, *owner, |classes| {
            classes.contains(&base)
        })
    }
}

/// Whether a caller that constructs the classes of `constructed`, each first in a list of it and the types above it,
/// may run a method of `owner` on a value of a type: it constructs neither a class `is_below` finds at or below that
/// type nor a namesake of `owner` in its file, or `owner` is a class it constructs or sits above one.
fn constructions_admit(
    graph: &Graph,
    constructed: &[Vec<SymbolAt>],
    owner: SymbolAt,
    is_below: impl Fn(&[SymbolAt]) -> bool,
) -> bool {
    let named = |class: SymbolAt| (class.file, graph.sym(class).qualified_name);
    let mut fixed = (constructed.iter())
        .filter(|classes| is_below(classes) || named(classes[0]) == named(owner))
        .peekable();
    fixed.peek().is_none() || fixed.any(|classes| classes.contains(&owner))
}

/// Whether a call from `caller` on a value of `outside`, a type the graph does not hold as
/// [`Cascade::outside_type`] reads it, may run `method`: a method of a class that writes `outside` as a parent, or
/// that a type above it writes so. A private method runs from the code of its own class alone. From outside such a
/// class, the classes the caller constructs narrow it as they do in [`Dispatching::may_run`].
pub(crate) fn may_run_on_outside(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    (caller, method, outside): (SymbolAt, SymbolAt, Str),
    constructed: &LazyCell<Rc<[Vec<SymbolAt>]>, impl FnOnce() -> Rc<[Vec<SymbolAt>]>>,
) -> bool {
    let graph = cascade.graph;
    let writes = |ty: SymbolAt| {
        (graph.file(ty.file).parents_of(ty.index).iter()).any(|parent| parent.written == outside)
    };
    let is_below = |class: SymbolAt| {
        writes(class) || (types.ancestors(class, class.file).iter()).any(|&ty| writes(ty))
    };
    let symbol = graph.sym(method);
    if symbol.kind != SymbolKind::Method {
        return false;
    }
    let Some(owner) = cascade.class_of(method).filter(|&class| is_below(class)) else {
        return false;
    };
    let class = cascade.class_of(caller);
    if !symbol.exported() && class != Some(owner) {
        return false;
    }
    class.is_some_and(is_below)
        || constructions_admit(graph, constructed, owner, |classes| {
            classes.iter().any(|&ty| writes(ty))
        })
}

/// The type `call`'s receiver names, as the resolver reads it, where it is the class of `method`, the method the call
/// binds, or a class or struct below it, as the parents read for implementors or the member walk reach it: a value of a
/// class is one of that class or of a class below it. Under [`DeclaredTypes::Nominal`] an interface below it counts as
/// a class does. None for another interface, a type the graph does not hold, and a call that spells no receiver. A C++
/// receiver that reads fields names the class its last field is declared as.
pub(crate) fn declared_class(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    call: &Call,
    method: SymbolAt,
) -> Option<Declared> {
    let graph = cascade.graph;
    if graph.sym(method).kind != SymbolKind::Method
        || matches!(cascade.conventions.implements, Implements::MethodSets(_))
    {
        return None;
    }
    let mut receiver = cascade.named_receiver(call)?;
    if cascade.conventions.scope_separator.is_some()
        && let Some(chain) = fields_spelled(graph.strings.resolve(receiver))
    {
        receiver = cascade.class_of_fields(call, chain)?.0;
    }
    let class = (cascade.class_from_the_root(call, receiver))
        .or_else(|| cascade.receiver_class(call, receiver))?;
    let base = cascade.class_of(method)?;
    let counts_below = match graph.sym(class).kind {
        SymbolKind::Class | SymbolKind::Struct => true,
        SymbolKind::Interface => matches!(
            cascade.conventions.declared_types,
            DeclaredTypes::Nominal(_)
        ),
        _ => false,
    };
    (cascade.is_part_of(base, class)
        || counts_below
            && (types.ancestors(class, class.file).contains(&base)
                || cascade.is_above(base, class)))
    .then_some(Declared {
        class,
        arguments: call.type_arguments,
    })
}

// constraint: `base.P` runs the accessor the base class has, whatever the value's class overrides, C# standard
// `expressions.md`:3040
/// How a use at `site` of a property written on `receiver` picks the property that runs, as [`names_the_member`] and
/// [`declared_class`] read a call: whether the use names the one that runs, as `base.Size` does, and the type the
/// receiver names, whose type arguments a use does not keep.
pub(crate) fn property_receiver(
    cascade: &Cascade<'_>,
    site: SymbolAt,
    receiver: UseReceiver,
) -> (bool, Option<Declared>) {
    let UseReceiver::Path(Some(path)) = receiver else {
        return (false, None);
    };
    let spelled = cascade.graph.strings.resolve(path);
    if cascade.conventions.base_receivers.contains(&spelled) {
        return (true, None);
    }
    let declared = (cascade.type_seen_from(site, path, |_| true)).map(|class| Declared {
        class,
        arguments: None,
    });
    (false, declared)
}

// constraint: a use of a C# property runs the accessor of the most derived implementation for the value's class, as a
// call of a method runs that method, C# standard `classes.md`:4563 and `interfaces.md`:1153, and a field has none
/// Whether `symbol` is a property that another may stand for where a use binds it: a field under
/// [`Implements::ClassOrInterface`], whose rules turn away a plain field by its signature.
pub(crate) fn is_a_property(conventions: &Conventions, symbol: &StoredSymbol) -> bool {
    symbol.kind == SymbolKind::Field
        && matches!(conventions.implements, Implements::ClassOrInterface { .. })
}

/// Whether another member may run in the place of `symbol`: a method, or a property as [`is_a_property`] reads one.
fn may_be_stood_for(conventions: &Conventions, symbol: &StoredSymbol) -> bool {
    symbol.kind == SymbolKind::Method || is_a_property(conventions, symbol)
}

/// Whether the types of `lineage` that name `declared`'s class among their parents give it other type arguments than
/// the receiver writes for it, as the language's [`TypeArguments`] reads the signatures of these types.
fn arguments_rule_out(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    lineage: &[SymbolAt],
    declared: Declared,
) -> bool {
    let (DeclaredTypes::Nominal(TypeArguments(rule_out)), Some(written)) =
        (cascade.conventions.declared_types, declared.arguments)
    else {
        return false;
    };
    let graph = cascade.graph;
    let signature = |at: SymbolAt| {
        graph
            .sym(at)
            .signature
            .map(|text| graph.strings.resolve(text))
    };
    let written = graph.strings.resolve(written);
    let (Some(generic), Some(at)) = (signature(declared.class), written.find('<')) else {
        return false;
    };
    let below = |one: &str, other: &str| {
        let (one, other) = (one_type(graph, one)?, one_type(graph, other)?);
        let qualified = |at: SymbolAt| graph.sym(at).qualified_name;
        Some(
            qualified(one.clone().next()?) == qualified(other.clone().next()?)
                || one.into_iter().any(|part| {
                    (types.ancestors(part, part.file).iter())
                        .any(|&above| other.clone().any(|at| at == above))
                }),
        )
    };
    let mut writers = (lineage.iter().copied())
        .filter(|&ty| {
            (types.named_by_parents(ty).iter().flatten()).any(|&named| named == declared.class)
        })
        .filter_map(signature);
    rule_out(generic, &mut writers, &written[at..], &below)
}

/// The class, struct or interface symbols `name` names, the parts of one type of one qualified name; `None` where it
/// names none, or types of several qualified names.
fn one_type<'g>(
    graph: &'g Graph,
    name: &str,
) -> Option<impl Iterator<Item = SymbolAt> + Clone + 'g> {
    let parts = (graph.named_as(name).iter().copied()).filter(move |&at| {
        matches!(
            graph.sym(at).kind,
            SymbolKind::Class | SymbolKind::Struct | SymbolKind::Interface
        )
    });
    let qualified = graph.sym(parts.clone().next()?).qualified_name;
    (parts.clone())
        .all(|at| graph.sym(at).qualified_name == qualified)
        .then_some(parts)
}

// constraint: a class inherits the methods of its superclass it does not override and may implement an interface of
// its own, JLS 8.4.8 and 8.1.5, so an instance of an interface may run a method its class inherits from a class that
// does not implement it, and a method of the name that does not override it overloads it, JLS 8.4.9
/// Whether a class below `owner`, the class of a method a call bound to `method` may run, is or sits below
/// `interface` and inherits that method, overriding it neither itself nor in a class between with a method of its name
/// that [`overrides`] it, so that a value of the interface may be an instance of a class that runs `owner`'s
/// method. False where `interface` is no interface: a value of a class
/// is one of a class below it, which inherits the method only from a class at or above it.
fn inherited_below(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    (owner, method): (SymbolAt, SymbolAt),
    interface: SymbolAt,
) -> bool {
    let graph = cascade.graph;
    if graph.sym(interface).kind != SymbolKind::Interface {
        return false;
    }
    let method = graph.sym(method);
    let overridden_in = |ty: SymbolAt| {
        (graph.named(method.name).iter()).any(|&at| {
            cascade.class_of(at) == Some(ty) && overrides(cascade, graph.sym(at), (method, true))
        })
    };
    let mut walked = vec![owner];
    let mut pending = vec![owner];
    while let Some(ty) = pending.pop() {
        for below in types.implementors_of(ty) {
            if walked.contains(&below) || overridden_in(below) {
                continue;
            }
            if below == interface || types.ancestors(below, below.file).contains(&interface) {
                return true;
            }
            walked.push(below);
            pending.push(below);
        }
    }
    false
}

/// Whether `call`, bound to `method`, names the member that runs, as [`NamedMemberCalls`] reads its spelling, so that
/// no method standing for `method` runs in its place. A class the receiver names is the class of `method` or one below
/// it, as the parents read for implementors reach it: a receiver that only spells some class's name is a value. An
/// interface's method holds no body to run, so a call bound to one names nothing: a PHP facade's static call binds the
/// interface the facade forwards to. A call on what a class's own call returned, as [`Call::on_an_instance`] holds it,
/// names the member too: the value is of that class and of none below it. Under
/// [`NamedMemberCalls::OnWrittenClasses`] the class is the one [`declared_class`] reads; where receivers name constants
/// it is the one the call bound through, and the method one of the class's own, since a constant can hold a value.
pub(crate) fn names_the_member(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    call: &Call,
    method: SymbolAt,
) -> bool {
    if call.on_an_instance.is_some() {
        return true;
    }
    let graph = cascade.graph;
    let conventions = &cascade.conventions;
    let strings = &graph.strings;
    let through_a_base = (call.receiver).is_some_and(|receiver| {
        conventions
            .base_receivers
            .contains(&strings.resolve(receiver))
    });
    let qualified = matches!(conventions.named_member_calls, NamedMemberCalls::Qualified)
        && (conventions.scope_separator)
            .is_some_and(|separator| strings.resolve(call.callee).contains(separator));
    let on_a_class = (call.receiver)
        .filter(|_| matches!(conventions.named_member_calls, NamedMemberCalls::OnClasses));
    let on_a_written_class = call.on_a_class
        && matches!(
            conventions.named_member_calls,
            NamedMemberCalls::OnWrittenClasses(_)
        )
        && !cascade.is_on_the_class_of_self(call);
    if !(through_a_base || qualified || on_a_class.is_some() || on_a_written_class)
        || graph.sym(method).kind != SymbolKind::Method
    {
        return false;
    }
    let Some(class) = cascade.class_of(method) else {
        return through_a_base || qualified;
    };
    graph.sym(class).kind != SymbolKind::Interface
        && (through_a_base
            || qualified
            || on_a_written_class
                && if conventions.bare_receivers == BareReceivers::Constants {
                    cascade.is_of_the_kind(true, method)
                } else {
                    declared_class((types, cascade), call, method).is_some()
                }
            || on_a_class.is_some_and(|receiver| {
                cascade.named(receiver).iter().any(|&at| {
                    matches!(graph.sym(at).kind, SymbolKind::Class | SymbolKind::Struct)
                        && (at == class || types.ancestors(at, at.file).contains(&class))
                })
            }))
}

/// The confidence of a call bound to `parent` at `bound` that runs `method` in its place: `bound`, or at most
/// [`confidence::FIRST_PARTY`] where `method`'s class reaches `parent`'s only through a parent an import's name reads,
/// as [`Types::imported_only`] reads it.
pub(crate) fn dispatched_confidence(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    (method, parent): (SymbolAt, SymbolAt),
    bound: u8,
) -> u8 {
    // constraint: only `Cascade::imported_base` reads a parent through an import's name, and only under
    // `ValueUses::Imported`, so elsewhere no class reaches a parent that way
    if cascade.conventions.value_uses != ValueUses::Imported {
        return bound;
    }
    let only = cascade
        .class_of(method)
        .and_then(|class| types.imported_only(class, method.file));
    let through_an_import = only.is_some_and(|only| {
        cascade
            .class_of(parent)
            .is_some_and(|class| only.contains(&class))
    });
    if through_an_import {
        bound.min(confidence::FIRST_PARTY)
    } else {
        bound
    }
}

/// The methods of `method`'s name that a call may bind and still run `method`: those a type its owner implements,
/// extends or includes declares, as [`Types::ancestors`] reads them, under [`Implements::Overrides`] those of them it
/// overrides, under [`Implements::ClassOrInterface`] those of a class it overrides and those of an interface it
/// implements, or under [`Implements::MethodSets`], those an interface near the owner's package declares whose every
/// method the owner's package gives the owner. Only the methods among `candidates` are looked at, so the methods of the
/// name a caller leaves out cost nothing. A constructor has none. A property has the properties it stands for in the
/// same way, where [`is_a_property`] reads it as one.
pub(crate) fn parent_methods<'g>(
    types: &Types<'g>,
    cascade: &Cascade<'g>,
    method: SymbolAt,
    candidates: impl IntoIterator<Item = SymbolAt>,
) -> Dispatching {
    let graph = cascade.graph;
    let symbol = graph.sym(method);
    let Some(owner) = symbol
        .owner
        .filter(|_| may_be_stood_for(&cascade.conventions, symbol))
    else {
        return Dispatching::default();
    };
    if cascade.is_a_constructor(symbol) {
        return Dispatching::default();
    }
    let candidates =
        (candidates.into_iter()).filter(|&at| at != method && graph.sym(at).kind == symbol.kind);
    let mut dispatching = match cascade.conventions.implements {
        Implements::MethodSets(same) => {
            let interfaces = MethodSets {
                types,
                cascade,
                same,
                owner,
                package: method.file,
            };
            if interfaces.is_an_interface(owner) {
                return Dispatching::default();
            }
            Dispatching {
                parents: candidates
                    .filter(|&at| interfaces.declares_satisfied(at))
                    .collect(),
                lineage: None,
            }
        }
        implements => {
            let Some(class) = cascade.class_of(method) else {
                return Dispatching::default();
            };
            let mut lineage = types.ancestors(class, method.file).to_vec();
            if implements == Implements::Traits {
                lineage.retain(|&ty| {
                    matches!(
                        graph.sym(ty).kind,
                        SymbolKind::Trait | SymbolKind::Interface
                    )
                });
            }
            if lineage.is_empty() {
                return Dispatching::default();
            }
            let reads_signatures = matches!(
                implements,
                Implements::Overrides(_) | Implements::ClassOrInterface { .. }
            );
            let parents = candidates
                .filter(|&at| {
                    cascade.class_of(at).is_some_and(|ty| {
                        lineage.contains(&ty)
                            && (!reads_signatures
                                || overrides(
                                    cascade,
                                    symbol,
                                    (graph.sym(at), graph.sym(ty).kind == SymbolKind::Interface),
                                ))
                    })
                })
                .collect();
            lineage.push(class);
            Dispatching {
                parents: without_hidden((types, cascade), (symbol, parents), &lineage),
                lineage: Some(lineage),
            }
        }
    };
    let parents = &mut dispatching.parents;
    for parent in parents.iter_mut() {
        *parent = cascade.canonical(*parent);
    }
    parents.sort_unstable_by_key(|&at| graph.order_of(at));
    parents.dedup();
    parents.retain(|&at| at != method);
    dispatching
}

// constraint: the member an override overrides is the one of its signature that the nearest base class that declares an
// accessible one declares, C# standard `classes.md`:2967, and one declared without `override` there hides those above
// it, :3092, as Roslyn's `OverriddenOrHiddenMembersHelpers.FindOverriddenOrHiddenMembers` stops at the first base type
// that declares one
/// `parents`, the members `method` overrides or implements, without those a class declares above another that declares
/// the member anew: one that `method` overrides and that is declared no override, one that does not override its own
/// signature. Where `method`, that one and the one above are not written alike, they may be two members, and the one
/// above stays. `lineage` is the types above the class of `method`, nearest first, then that class. Every one of
/// `parents` under any reading but [`Implements::ClassOrInterface`], and where a class declares none of them.
fn without_hidden(
    (types, cascade): (&Types<'_>, &Cascade<'_>),
    (method, mut parents): (&StoredSymbol, Vec<SymbolAt>),
    lineage: &[SymbolAt],
) -> Vec<SymbolAt> {
    let graph = cascade.graph;
    let is_a_class = |ty: SymbolAt| graph.sym(ty).kind != SymbolKind::Interface;
    let is_of_a_class = |&at: &SymbolAt| cascade.class_of(at).is_some_and(is_a_class);
    let (Implements::ClassOrInterface { .. }, [above @ .., _]) =
        (cascade.conventions.implements, lineage)
    else {
        return parents;
    };
    if !parents.iter().any(is_of_a_class) {
        return parents;
    }
    let named = graph.named(method.name);
    let is_anew = |at: SymbolAt, ty: SymbolAt| {
        let symbol = graph.sym(at);
        symbol.kind == method.kind
            && cascade.class_of(at) == Some(ty)
            && overrides(cascade, method, (symbol, false))
            && !overrides(cascade, symbol, (symbol, false))
            && cascade.are_written_alike(symbol, method)
    };
    let nearest = (above.iter())
        .filter(|&&ty| is_a_class(ty))
        .find_map(|&ty| {
            (graph.in_file(named, ty.file).iter())
                .find(|&&at| is_anew(at, ty))
                .map(|&at| (ty, graph.sym(at)))
        });
    if let Some((ty, anew)) = nearest {
        let hidden = types.ancestors(ty, ty.file);
        parents.retain(|&at| {
            !(cascade.class_of(at)).is_some_and(|base| is_a_class(base) && hidden.contains(&base))
                || !cascade.are_written_alike(anew, graph.sym(at))
        });
    }
    parents
}

/// Whether `method` overrides `parent`, a method of its name, or implements it where `in_an_interface` says the
/// method takes the place of `parent` in an interface's mapping: under [`Implements::Overrides`] where the language's
/// [`SameMethod`] says so from their signatures, under [`Implements::ClassOrInterface`] where the one of the two
/// it reads says so, an interface's only where `method` is exported, and under any other reading where it takes as many
/// arguments.
fn overrides(
    cascade: &Cascade<'_>,
    method: &StoredSymbol,
    (parent, in_an_interface): (&StoredSymbol, bool),
) -> bool {
    let signatures = || signatures(cascade.graph, method, parent);
    match cascade.conventions.implements {
        Implements::ClassOrInterface {
            interface: ImplementsMember(implements),
            ..
        } if in_an_interface => {
            method.exported()
                && (signatures().zip(parent.owner)).is_some_and(|((own, parent), interface)| {
                    implements(own, parent, cascade.graph.strings.resolve(interface))
                })
        }
        Implements::Overrides(SameMethod(overrides))
        | Implements::ClassOrInterface {
            class: SameMethod(overrides),
            ..
        } => signatures().is_some_and(|(own, parent)| overrides(own, parent)),
        _ => method.most_arguments == parent.most_arguments,
    }
}

/// The signatures of `method` and `other`, where the language records both.
pub(crate) fn signatures<'g>(
    graph: &'g Graph,
    method: &StoredSymbol,
    other: &StoredSymbol,
) -> Option<(&'g str, &'g str)> {
    let text = |signature: Option<Str>| signature.map(|text| graph.strings.resolve(text));
    text(method.signature).zip(text(other.signature))
}

/// The methods of `parent`'s name that a call bound to `parent` may run in its place: those whose parents, as
/// [`parent_methods`] reads them, hold it, each once, in the order the graph holds them, with how a call may run it.
/// None for a symbol that is neither a method nor a property, and none for a method no other method's parents can hold:
/// under [`Implements::MethodSets`] one no interface declares, under [`Implements::Traits`] one no trait or interface
/// declares, and under any other reading one outside a class.
pub(crate) fn implementations<'g>(
    types: &Types<'g>,
    cascade: &Cascade<'g>,
    parent: SymbolAt,
) -> Vec<(SymbolAt, Dispatching)> {
    implementations_of_each(types, cascade, &[parent])
}

/// [`implementations`] of each of `parents`, the methods or the properties of one name, each as
/// [`Cascade::canonical`] reads it: the members whose parents hold one of them, each once, in the order the graph
/// holds them, with the ones of `parents` it may run in place of in [`Dispatching::parents`].
pub(crate) fn implementations_of_each<'g>(
    types: &Types<'g>,
    cascade: &Cascade<'g>,
    parents: &[SymbolAt],
) -> Vec<(SymbolAt, Dispatching)> {
    let graph = cascade.graph;
    let Some(&parent) = parents.first() else {
        return Vec::new();
    };
    let symbol = graph.sym(parent);
    if !may_be_stood_for(&cascade.conventions, symbol) {
        return Vec::new();
    }
    let may_be_a_parent = |at: SymbolAt| match cascade.conventions.implements {
        Implements::MethodSets(_) => (graph.sym(at).owner).is_some_and(|owner| {
            (graph.in_file(graph.named(owner), at.file).iter())
                .any(|&ty| graph.sym(ty).kind == SymbolKind::Interface)
        }),
        Implements::Traits => cascade.class_of(at).is_some_and(|ty| {
            matches!(
                graph.sym(ty).kind,
                SymbolKind::Trait | SymbolKind::Interface
            )
        }),
        _ => cascade.class_of(at).is_some(),
    };
    let named = graph.named(symbol.name);
    let spelled: Vec<SymbolAt> = (named.iter().copied())
        .filter(|&at| parents.contains(&cascade.canonical(at)) && may_be_a_parent(at))
        .collect();
    if spelled.is_empty() {
        return Vec::new();
    }
    (named.iter().copied())
        .filter(|&method| cascade.canonical(method) == method)
        .filter_map(|method| {
            let dispatching = parent_methods(types, cascade, method, spelled.iter().copied());
            (!dispatching.parents.is_empty()).then_some((method, dispatching))
        })
        .collect()
}

/// The types that implement `interface` by their method sets under [`Implements::MethodSets`], as
/// [`parent_methods`] reads an interface for a method: each type, other than an interface or an alias, that declares a
/// method of a name the interface spells, the one the fewest symbols share, and that its package gives every method the
/// interface spells, once for each method of that name it declares. Empty under another reading, and for a type that is
/// no interface.
pub(crate) fn method_set_implementors<'g>(
    types: &Types<'g>,
    cascade: &Cascade<'g>,
    interface: SymbolAt,
) -> Vec<SymbolAt> {
    let graph = cascade.graph;
    let Implements::MethodSets(same) = cascade.conventions.implements else {
        return Vec::new();
    };
    if graph.sym(interface).kind != SymbolKind::Interface {
        return Vec::new();
    }
    let Some(spelled) = rarest_method(types, cascade, interface, &mut Vec::new()) else {
        return Vec::new();
    };
    let mut found: Vec<SymbolAt> = Vec::new();
    for &method in graph.named(spelled) {
        let symbol = graph.sym(method);
        let Some(owner) = symbol.owner.filter(|_| symbol.kind == SymbolKind::Method) else {
            continue;
        };
        let interfaces = MethodSets {
            types,
            cascade,
            same,
            owner,
            package: method.file,
        };
        let listed = found.len();
        found.extend((graph.named(owner).iter().copied()).filter(|&at| {
            let kind = graph.sym(at).kind;
            kind.is_type()
                && !matches!(kind, SymbolKind::Interface | SymbolKind::TypeAlias)
                && interfaces.in_the_package(at.file)
        }));
        if found.len() > listed && !interfaces.implements(interface) {
            found.truncate(listed);
        }
    }
    found
}

/// The name of a method `interface` spells, or one an interface it embeds spells, that the fewest symbols share.
fn rarest_method(
    types: &Types<'_>,
    cascade: &Cascade<'_>,
    interface: SymbolAt,
    walked: &mut Vec<SymbolAt>,
) -> Option<Str> {
    if walked.contains(&interface) {
        return None;
    }
    walked.push(interface);
    let graph = cascade.graph;
    let name = graph.sym(interface).name;
    let own = (graph.file(interface.file).symbols.iter())
        .filter(|symbol| symbol.kind == SymbolKind::Method && symbol.owner == Some(name))
        .map(|symbol| symbol.name)
        .min_by_key(|&method| graph.named(method).len());
    own.or_else(|| {
        (types.named_by_parents(interface).iter().flatten())
            .filter(|&&at| graph.sym(at).kind == SymbolKind::Interface)
            .find_map(|&at| rarest_method(types, cascade, at, walked))
    })
}

/// The interfaces one type implements by its method set: the type `owner` names in the package of the file at
/// `package`.
struct MethodSets<'a, 'g> {
    types: &'a Types<'g>,
    cascade: &'a Cascade<'g>,
    same: SameMethod,
    owner: Str,
    package: u32,
}

impl MethodSets<'_, '_> {
    fn in_the_package(&self, file: u32) -> bool {
        let graph = self.cascade.graph;
        let (a, b) = (graph.file(file), graph.file(self.package));
        a.dir == b.dir && a.package == b.package
    }

    fn is_an_interface(&self, name: Str) -> bool {
        let graph = self.cascade.graph;
        graph
            .named(name)
            .iter()
            .any(|&at| graph.sym(at).kind == SymbolKind::Interface && self.in_the_package(at.file))
    }

    /// Whether `method` is a method of an interface the owner implements, declared in its package, or in one that its
    /// package imports or that imports its package.
    fn declares_satisfied(&self, method: SymbolAt) -> bool {
        let graph = self.cascade.graph;
        let interface = (graph.sym(method).owner).and_then(|owner| {
            (graph
                .in_file(graph.named(owner), method.file)
                .iter()
                .copied())
            .find(|&at| graph.sym(at).kind == SymbolKind::Interface)
        });
        interface.is_some_and(|interface| self.implements(interface))
    }

    /// Whether the owner implements `interface`, declared in its package, or in one that its package imports or that
    /// imports its package.
    fn implements(&self, interface: SymbolAt) -> bool {
        (self.in_the_package(interface.file)
            || self.imports(self.package, interface.file)
            || self.imports(interface.file, self.package))
            && self.is_satisfied(interface, &mut Vec::new())
    }

    // constraint: an import includes every file of the package it names that the importer's build reads, so the
    // includers of the first such file are the package's importers
    /// Whether the package of the file at `file` imports that of the file at `other`.
    fn imports(&self, file: u32, other: u32) -> bool {
        let graph = self.cascade.graph;
        let dir = graph.file(file).dir;
        let mut importers = (graph.package_files(graph.file(other).dir).iter())
            .map(|&held| graph.includers_of(held).peekable());
        importers
            .find_map(|mut includers| includers.peek().is_some().then_some(includers))
            .is_some_and(|mut includers| includers.any(|includer| graph.file(includer).dir == dir))
    }

    fn is_satisfied(&self, interface: SymbolAt, walked: &mut Vec<SymbolAt>) -> bool {
        if walked.contains(&interface) {
            return true;
        }
        walked.push(interface);
        let graph = self.cascade.graph;
        let name = graph.sym(interface).name;
        let mut methods = (graph.file(interface.file).symbols.iter())
            .filter(|symbol| symbol.kind == SymbolKind::Method && symbol.owner == Some(name))
            .peekable();
        let embedded = self.types.named_by_parents(interface);
        (methods.peek().is_some() || !embedded.is_empty())
            && methods.all(|declared| self.owner_declares(declared))
            && embedded.iter().all(|named| {
                named.iter().any(|&at| {
                    graph.sym(at).kind == SymbolKind::Interface && self.is_satisfied(at, walked)
                })
            })
    }

    fn owner_declares(&self, declared: &StoredSymbol) -> bool {
        let graph = self.cascade.graph;
        let strings = &graph.strings;
        let Some(spelled) = declared
            .signature
            .map(|signature| strings.resolve(signature))
        else {
            return false;
        };
        graph.named(declared.name).iter().any(|&at| {
            let symbol = graph.sym(at);
            symbol.kind == SymbolKind::Method
                && symbol.owner == Some(self.owner)
                && self.in_the_package(at.file)
                && (symbol.signature)
                    .is_some_and(|signature| (self.same.0)(strings.resolve(signature), spelled))
        })
    }
}
