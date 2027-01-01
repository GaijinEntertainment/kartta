use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::hash::Hash;
use std::rc::Rc;

use foldhash::fast::FixedState;
use hashbrown::{HashMap, HashSet};
use kartta_lang::scalar::{Parameter, parse_parameters};
use kartta_lang::{
    Access, BareReceivers, BuiltApart, CallableRole, CallsApart, CallsOnValues, Conventions,
    DeclaredTypes, FILE_SCOPE, FreeFunctions, Implements, ImportBinding, IncludeLookup,
    IncludeReach, IncludedRuntimeMembers, InheritedMembers, LocalFunctions, MemberCalls,
    ModuleMembers, NamespaceCalls, NamespaceTypes, Overloads, OwnMembers, ParentSpelling,
    Receivers, Recursion, SymbolFlags, SymbolKind, Twins, TypeConstructions, UntypedMembers,
    ValueUses, path,
};

use crate::candidates::{CandidateSet, Candidates, Gate, INDEXED_FROM};
use crate::confidence::{self, Certainty};
use crate::graph::{
    Graph, QUALIFIER_SEPARATORS, is_call_target_symbol, last_segment, or_if_none, tails,
};
use crate::members::DataNamed;
use crate::resolution::Miss;
use crate::scope::{Ancestors, OwnerMember, Reach, Scoped, Shape, is_value};
use crate::stored::{Entry, Site, StoredBinding, StoredSymbol, SymbolAt, UseReceiver};
use crate::strings::Str;
use crate::twins::{Twin, heads_a_specialization, kept, names_one_scope, written_scope};
use crate::typed::{Typed, Value};

pub(crate) const THROUGH_INCLUDES_MAX_DEFINITIONS: usize = 32;

/// What the constant a receiver names holds, where capitalised receivers name constants, as its
/// [value types](kartta_lang::Symbol::value_types) record.
#[derive(Clone, Copy)]
enum ConstantValue<'g> {
    /// The receiver names a class or a module, a constant the graph does not hold, or a value that records no type.
    NoValueType,
    /// A value of a class the empty path says the extraction cannot name, or values of several classes.
    Untold,
    /// The class, spelled as a receiver names it, and whether the constant is that class rather than an instance.
    Holds(&'g str, bool),
}

/// The names a receiver that spells a union under [`Receivers::ReturnPaths`] gives its types.
pub(crate) fn types_of(union: &str) -> impl Iterator<Item = &str> {
    union
        .split('|')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// What the graph found of the type a receiver spells as a path of calls or a union, which it read in place of a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReceiverType {
    /// Nothing, as of a receiver that spells a name or no type.
    Unread,
    /// The graph holds no definition of the type, or of any type of the union.
    Outside,
    /// The union names a type the graph holds, and none of those declares a member of the call's name: the union as the
    /// call spells it, since the receiver is one of its types.
    Undeclaring(Str),
    /// Several types of the union each declare a member of the call's name.
    Several,
    /// The receiver is a name the source writes where a class may stand, and the file shows that no class or namespace
    /// of that name in the graph declares the member for it: the name is a value's, comes from outside the graph, or
    /// is one an import binds to a class that holds no such member.
    NoClass,
    /// The caller's file, or the type a path of calls starts at, shows the value to be of a type outside the graph, so
    /// that of the graph's members it has a trait's alone.
    ValueFromOutside,
}

#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a mark of how the call is written, read on its own by the tiers that care, as the stored \
              call keeps them in separate bits"
)]
pub(crate) struct Call {
    pub(crate) file: u32,
    pub(crate) caller: u32,
    pub(crate) callee: Str,
    /// The callee as written where its last name takes template arguments, which `callee` leaves out.
    pub(crate) written_callee: Option<Str>,
    pub(crate) receiver: Option<Str>,
    /// What the call binds where the receiver is an instance of a class the graph holds, or a name an import binds to
    /// such a class, under [`Receivers::ReturnedInstances`].
    pub(crate) on_an_instance: Option<Result<Bound, Miss>>,
    /// Where the receiver's name is spelled: at the call, or, for the type a path of calls or a field gives, at the
    /// method or the field that declares it.
    pub(crate) receiver_site: SymbolAt,
    /// The confidence at which the call binds a member of its receiver's type: [`confidence::RECEIVER`], or less where
    /// the graph cannot tell that type from a namesake.
    pub(crate) receiver_tier: u8,
    /// The receiver as written, under [`DeclaredTypes::Nominal`] where it ends in the type arguments of its type, which
    /// `receiver` leaves out.
    pub(crate) type_arguments: Option<Str>,
    pub(crate) written_from_root: bool,
    pub(crate) names_a_runtime_method: bool,
    pub(crate) on_a_class: bool,
    pub(crate) binds_apart: bool,
    pub(crate) calls_a_method: bool,
    pub(crate) calls_a_value: bool,
    pub(crate) sends_a_message: bool,
    pub(crate) initializes_by_default: bool,
    pub(crate) made_by_a_container: bool,
    pub(crate) names_no_type: bool,
    pub(crate) receiver_type: ReceiverType,
    /// Whether a closure in the caller's code holds the call, as [`kartta_lang::CallRef::in_closure`] says.
    pub(crate) in_closure: bool,
    /// Whether a value no definition around the call shows may be in scope, as
    /// [`kartta_lang::CallRef::on_an_unseen_value`] says.
    pub(crate) on_an_unseen_value: bool,
    pub(crate) arguments: u8,
    /// The types of its arguments, as [`kartta_lang::CallRef::argument_types`] says.
    pub(crate) argument_types: Option<Str>,
    pub(crate) local: Option<SymbolAt>,
    pub(crate) line: u32,
}

impl Call {
    /// A bare call of `callee` from `site` with no line, as a use asks the tiers of a call.
    pub(crate) const fn bare(site: SymbolAt, callee: Str) -> Self {
        Self {
            file: site.file,
            caller: site.index,
            callee,
            written_callee: None,
            receiver: None,
            on_an_instance: None,
            receiver_site: site,
            receiver_tier: confidence::RECEIVER,
            type_arguments: None,
            written_from_root: false,
            names_a_runtime_method: false,
            on_a_class: false,
            binds_apart: false,
            calls_a_method: false,
            calls_a_value: false,
            sends_a_message: false,
            initializes_by_default: false,
            made_by_a_container: false,
            names_no_type: false,
            receiver_type: ReceiverType::Unread,
            in_closure: false,
            on_an_unseen_value: false,
            arguments: 0,
            argument_types: None,
            local: None,
            line: 0,
        }
    }

    pub(crate) const fn caller_at(&self) -> SymbolAt {
        SymbolAt::new(self.file, self.caller)
    }

    const fn receiver_meaning(&self) -> Meaning {
        if self.on_a_class {
            Meaning::Value
        } else {
            Meaning::Type
        }
    }

    /// The receiver an answer shows: the whole union where the cascade read it as one of its types in vain.
    pub(crate) const fn shown_receiver(&self) -> Option<Str> {
        match self.receiver_type {
            ReceiverType::Undeclaring(union) => Some(union),
            _ => self.receiver,
        }
    }

    const fn form(&self) -> (bool, bool, bool, u8, bool, bool) {
        (
            self.binds_apart,
            self.calls_a_method,
            self.names_no_type,
            self.arguments,
            self.arguments != 0 && self.receiver.is_some(),
            self.sends_a_message,
        )
    }
}

pub(crate) type Bound = (SymbolAt, u8);

/// Why a use binds no definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UseMiss {
    /// What it names lies outside the graph, or nothing the graph holds can stand for it.
    Elsewhere,
    /// Definitions of the name may be meant, and no tier picks one.
    Ambiguous,
    /// Fields of the name may be meant, and no tier picks one; no other member of the name is a candidate.
    AmbiguousField,
}

/// What a name stands for where it is written: a type in an annotation, a value that holds members before a `.`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    Type,
    Value,
}

/// The types a name means where a file spells it: the name the graph holds them under, and the confidence at which a
/// call binds a member of theirs.
pub(crate) struct HeldType {
    pub(crate) name: Str,
    pub(crate) types: Vec<SymbolAt>,
    pub(crate) tier: u8,
}

/// A module's file, a name it exports, and the names after it, which a namespace of that name holds.
type Exported<'w> = (u32, Str, &'w str);

/// What an import that binds a name leads that name to.
enum Led<'w> {
    To(Exported<'w>),
    OutsideTheGraph,
}

/// The index of each type that a body of a file declares, with that of the innermost function around it.
pub(crate) type LocalTypes = Rc<[(u32, u32)]>;

/// A name an import binds: the directory or the file it imports, and the name the import reaches there, which differs
/// from the bound name under an alias.
#[derive(Debug, Clone, Copy)]
struct NamedImport {
    name: Str,
    target: ImportedDir,
    source: Str,
    /// Whether the import writes the bound name as an alias, which on a module's file names an item of it.
    is_aliased: bool,
}

// constraint: a required module is the name an included file goes by or the alias a `require` gives that file, beside
// that file
#[derive(Debug, Default)]
struct Bindings {
    named: Vec<NamedImport>,
    defaults: Vec<(Str, u32)>,
    dot_dirs: Vec<Str>,
    dot_names: Vec<Str>,
    modules: bool,
    required: Vec<(Str, u32)>,
    /// Under [`ModuleMembers::Reached`], each name an import binds to an item, with the place of the definition whose
    /// body alone it is bound in, if any.
    items: Vec<(Option<u32>, Str, Import)>,
}

/// What an import binds a name to: the item of the name `item` that the module's file `module` holds, or that module
/// itself where no item is named; code outside the graph where no module is.
#[derive(Debug, Clone, Copy)]
struct Import {
    module: Option<Str>,
    item: Option<Str>,
}

/// What the imports of a file bind one name to, and whether in the body of one definition alone.
#[derive(Debug, Default)]
struct Imports {
    bound: Vec<Import>,
    in_a_body: bool,
}

impl Import {
    const fn of(binding: StoredBinding) -> Self {
        Self {
            module: binding.target_dir,
            item: Some(binding.last_segment),
        }
    }
}

impl Imports {
    fn name_an_item(&self) -> bool {
        (self.bound.iter()).any(|import| import.module.is_some() && import.item.is_some())
    }
}

pub(crate) type Derived<K, V> = RefCell<HashMap<K, V, FixedState>>;

// constraint: the call targets of one name, of the call's form, a call apart, a method call or neither, with the
// arguments it passes, and among those the ones the caller's package binds by name where it is gated, else every one
type CandidatesKey = (Str, (bool, bool, bool, u8, bool, bool), Option<Str>);

pub(crate) fn derived<K: Eq + Hash, V: Clone>(
    cache: &Derived<K, V>,
    key: K,
    derive: impl FnOnce() -> V,
) -> V {
    if let Some(held) = cache.borrow().get(&key) {
        return held.clone();
    }
    let value = derive();
    cache.borrow_mut().insert(key, value.clone());
    value
}

pub(crate) struct Cascade<'g> {
    pub(crate) graph: &'g Graph,
    pub(crate) conventions: Conventions,
    star: Option<Str>,
    bindings: Derived<u32, Rc<Bindings>>,
    candidates: Derived<CandidatesKey, Rc<Candidates<'g>>>,
    referenceable: Derived<Str, Rc<Candidates<'g>>>,
    pub(crate) data_named: Derived<Str, Rc<DataNamed<'g>>>,
    includes: Derived<u32, Rc<[u32]>>,
    closures: Derived<u32, Rc<[u32]>>,
    roots: Derived<u32, Rc<[u32]>>,
    canonical: Derived<SymbolAt, SymbolAt>,
    declarations: Derived<SymbolAt, Rc<[SymbolAt]>>,
    constructor_types: Derived<SymbolAt, Option<Rc<[SymbolAt]>>>,
    pub(crate) type_ancestors: Derived<SymbolAt, Option<Rc<Ancestors>>>,
    pub(crate) owner_ancestors: Derived<Str, Option<Rc<Ancestors>>>,
    pub(crate) receiver_types: Derived<(SymbolAt, Str), Value<'g>>,
    pub(crate) evaluations: Cell<u16>,
    // constraint: `scoped` sets it where a scope tier passes over the call's caller or a member of its owner, and
    // `resolve_by_name` reads it, keeping the value of a resolution it runs inside of
    pub(crate) passed_over_the_caller: Cell<bool>,
    // constraint: a written definition is likelier a call's callee than a namesake a macro invocation writes, so a call
    // the cascade binds to a made one or leaves ambiguous among a name's made ones runs again on a twin that holds the
    // written ones alone, and takes what that run binds
    written_only: bool,
    written: OnceCell<Box<Self>>,
    made_names: Derived<Str, bool>,
    past_a_conditional: Derived<(SymbolAt, bool), Option<SymbolAt>>,
    pub(crate) classes: Derived<SymbolAt, Option<SymbolAt>>,
    types_named: Derived<(u32, Str), Option<SymbolAt>>,
    pub(crate) local_types: Derived<u32, LocalTypes>,
}

impl<'g> Cascade<'g> {
    pub(crate) fn new(graph: &'g Graph) -> Self {
        Self::of(graph, false)
    }

    fn of(graph: &'g Graph, written_only: bool) -> Self {
        Self {
            graph,
            conventions: graph.conventions,
            star: graph.strings.get("*"),
            bindings: RefCell::default(),
            candidates: RefCell::default(),
            referenceable: RefCell::default(),
            data_named: RefCell::default(),
            includes: RefCell::default(),
            closures: RefCell::default(),
            roots: RefCell::default(),
            canonical: RefCell::default(),
            declarations: RefCell::default(),
            constructor_types: RefCell::default(),
            type_ancestors: RefCell::default(),
            owner_ancestors: RefCell::default(),
            receiver_types: RefCell::default(),
            evaluations: Cell::new(0),
            passed_over_the_caller: Cell::new(false),
            written_only,
            written: OnceCell::new(),
            made_names: RefCell::default(),
            past_a_conditional: RefCell::default(),
            classes: RefCell::default(),
            types_named: RefCell::default(),
            local_types: RefCell::default(),
        }
    }

    pub(crate) fn call(&self, site: Site) -> Call {
        let file = self.graph.file(site.file);
        match site.entry() {
            Entry::Call(index) => {
                let call = file.calls[index as usize];
                let (receiver, type_arguments) = self.without_type_arguments(call.receiver);
                let unargued = self.graph.unargued_callee(call.callee);
                self.with_returned_receiver(Call {
                    file: site.file,
                    caller: call.caller(),
                    callee: unargued.unwrap_or(call.callee),
                    written_callee: unargued.map(|_| call.callee),
                    receiver,
                    on_an_instance: None,
                    receiver_site: SymbolAt::new(site.file, call.caller()),
                    receiver_tier: confidence::RECEIVER,
                    type_arguments,
                    written_from_root: call.is_written_from_root(),
                    names_a_runtime_method: call.receiver.is_some()
                        && self.is_runtime_method(call.callee),
                    on_a_class: call.is_on_a_class(),
                    binds_apart: call.binds_apart(),
                    calls_a_method: call.calls_a_method(),
                    calls_a_value: call.calls_a_value(),
                    sends_a_message: call.sends_a_message(),
                    initializes_by_default: call.initializes_by_default(),
                    made_by_a_container: call.is_made_by_a_container(),
                    names_no_type: self.graph.names_no_type(site.file),
                    receiver_type: ReceiverType::Unread,
                    in_closure: call.is_in_closure(),
                    on_an_unseen_value: call.is_on_an_unseen_value(),
                    arguments: call.arguments(),
                    argument_types: file.argument_types(index),
                    local: None,
                    line: call.line(),
                })
            }
            Entry::LocalCall(index) => {
                let call = file.local_calls[index as usize];
                Call {
                    file: site.file,
                    caller: call.caller,
                    callee: file.symbols[call.local as usize].name,
                    written_callee: None,
                    receiver: None,
                    on_an_instance: None,
                    receiver_site: SymbolAt::new(site.file, call.caller),
                    receiver_tier: confidence::RECEIVER,
                    type_arguments: None,
                    written_from_root: false,
                    names_a_runtime_method: false,
                    on_a_class: false,
                    binds_apart: false,
                    calls_a_method: false,
                    calls_a_value: false,
                    sends_a_message: false,
                    initializes_by_default: false,
                    made_by_a_container: false,
                    names_no_type: false,
                    receiver_type: ReceiverType::Unread,
                    in_closure: call.is_in_closure(),
                    on_an_unseen_value: false,
                    arguments: 0,
                    argument_types: None,
                    local: Some(SymbolAt::new(site.file, call.local)),
                    line: call.line(),
                }
            }
        }
    }

    // constraint: the graph interns a receiver without the type arguments it ends in beside the receiver as written
    /// `receiver` without the type arguments it ends in under [`DeclaredTypes::Nominal`], and the receiver as written
    /// where it ends in some.
    fn without_type_arguments(&self, receiver: Option<Str>) -> (Option<Str>, Option<Str>) {
        let (DeclaredTypes::Nominal(_), Some(written)) =
            (self.conventions.declared_types, receiver)
        else {
            return (receiver, None);
        };
        let strings = &self.graph.strings;
        let spelled = strings.resolve(written);
        spelled.find('<').map_or((receiver, None), |at| {
            (strings.get(&spelled[..at]), Some(written))
        })
    }

    fn is_runtime_method(&self, callee: Str) -> bool {
        let methods = self.conventions.runtime_methods;
        !methods.is_empty()
            && methods
                .binary_search(&self.graph.strings.resolve(callee))
                .is_ok()
    }

    pub(crate) fn reads_pasted_bodies(&self) -> bool {
        self.conventions.receivers == Receivers::PastedBodies
    }

    pub(crate) fn implicit_receiver(&self) -> bool {
        self.conventions.own_members == OwnMembers::First
    }

    pub(crate) fn bare_call_reaches_own_type(&self) -> bool {
        self.conventions.own_members == OwnMembers::Fallback
    }

    pub(crate) fn bare_call_reaches_members(&self) -> bool {
        self.implicit_receiver()
            || self.conventions.inherited_members != InheritedMembers::Unreached
    }

    pub(crate) const fn is_call_target(&self, symbol: &StoredSymbol) -> bool {
        is_call_target_symbol(symbol)
            && (self.conventions.values_are_call_targets || !is_value(symbol.kind))
    }

    pub(crate) fn named(&self, name: Str) -> &'g [SymbolAt] {
        self.graph.named(name)
    }

    pub(crate) fn holder(&self, at: SymbolAt) -> Option<SymbolAt> {
        self.graph
            .file(at.file)
            .holder(at.index)
            .map(|index| SymbolAt::new(at.file, index))
    }

    pub(crate) fn qualified(&self, qualified: Str) -> Option<SymbolAt> {
        self.qualified_as(qualified).min_by_key(|&at| {
            (
                !self.is_call_target(self.graph.sym(at)),
                self.graph.order_of(at),
            )
        })
    }

    pub(crate) fn qualified_as(&self, qualified: Str) -> impl Iterator<Item = SymbolAt> + '_ {
        let named = |tail: &str| {
            self.graph
                .strings
                .get(tail)
                .map_or(&[][..], |tail| self.named(tail))
        };
        let is_it = move |at: &SymbolAt| self.graph.sym(*at).qualified_name == qualified;
        let mut tails = tails(self.graph.strings.resolve(qualified));
        let last = self
            .named(qualified)
            .iter()
            .chain(tails.next().map_or(&[][..], named))
            .copied()
            .filter(is_it);
        or_if_none(last, tails.flat_map(named).copied().filter(is_it))
    }

    pub(crate) fn is_candidate(&self, call: &Call, at: SymbolAt) -> bool {
        let caller = call.caller_at();
        self.is_candidate_in((self.holder(caller).unwrap_or(caller), call), at)
    }

    fn is_candidate_in(&self, (scope, call): (SymbolAt, &Call), at: SymbolAt) -> bool {
        let file = self.graph.file(at.file);
        let symbol = &file.symbols[at.index as usize];
        !(at.file == call.file && self.binds_past_its_file(call))
            && self.is_call_target(symbol)
            && self.is_of_the_call_s_form(call, symbol.kind)
            && !self.names_a_type(call, symbol)
            && self.answers_the_send(call, symbol)
            && self.takes_its_arguments(call, at, symbol)
            && self.binds_if_made(symbol.kind, symbol.flags)
            && !self.extends_no_receiver_in_scope(call, at)
            && !self.is_out_of_a_call_s_name(call, at)
            && (file.locals.is_empty()
                || file.holder(at.index).is_none_or(|holder| {
                    (symbol.owner.is_some() && SymbolAt::new(at.file, holder) == scope)
                        || (self.reaches_escaped_locals(call) && !is_value(symbol.kind))
                }))
    }

    /// Whether `call` binds no definition of its own file, as [`CallsApart::PastTheirFile`] says.
    const fn binds_past_its_file(&self, call: &Call) -> bool {
        call.binds_apart && matches!(self.conventions.calls_apart, CallsApart::PastTheirFile)
    }

    // constraint: an extension method is a static method whose first parameter takes the value a call on a value is
    // written on, C# standard `classes.md`:3507, so a call written on no value, bare or through a class, which no
    // value of the extension's own class can be (`classes.md`:151), passes that parameter among its arguments
    /// Whether `call` passes the extension method at `at` the parameter a receiver fills as one of its arguments.
    pub(crate) fn passes_the_extended(&self, call: &Call, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        matches!(
            self.conventions.member_calls,
            MemberCalls::MembersOrTypedExtensions(_)
        ) && symbol.kind == SymbolKind::Method
            && call
                .receiver
                .is_none_or(|receiver| Some(receiver) == symbol.owner)
            && !self.graph.file(at.file).parents_of(at.index).is_empty()
    }

    /// Whether `call` takes `symbol`, at `at`, by its count of arguments, the one that fills an extension method's
    /// extended parameter left out where the call passes it as an argument.
    fn takes_its_arguments(&self, call: &Call, at: SymbolAt, symbol: &StoredSymbol) -> bool {
        if !self.passes_the_extended(call, at) {
            return Self::takes_the_arguments(call, symbol);
        }
        (call.arguments.checked_sub(1)).is_some_and(|arguments| {
            Self::takes_the_arguments(&Call { arguments, ..*call }, symbol)
        })
    }

    const fn reaches_escaped_locals(&self, call: &Call) -> bool {
        matches!(
            self.conventions.local_functions,
            LocalFunctions::CarriedByValues
        ) && call.calls_a_value
    }

    // constraint: a value a macro invocation writes is a list's entry, rust-analyzer's `sym::Some` among them, so a
    // call of its name means a namesake outside the graph
    const fn binds_if_made(&self, kind: SymbolKind, flags: SymbolFlags) -> bool {
        !flags.is_made() || !(self.written_only || is_value(kind))
    }

    // constraint: a method call calls a method, never the value of a variable or a constant
    const fn is_of_the_call_s_form(&self, call: &Call, kind: SymbolKind) -> bool {
        (!matches!(self.conventions.calls_apart, CallsApart::Marked)
            || call.binds_apart == matches!(kind, SymbolKind::Macro))
            && !(call.calls_a_method && is_value(kind))
    }

    // constraint: a method call names a member, never a type or the constructor that stands for one; C has no
    // constructor, looks a called name up apart from a tag, and writes a typedef's name in no expression (clang
    // llvmorg-21.1.8 `lib/Sema/SemaLookup.cpp`:223-225, `lib/AST/DeclBase.cpp`:936-938,
    // `lib/Parse/ParseExpr.cpp`:1325)
    fn names_a_type(&self, call: &Call, symbol: &StoredSymbol) -> bool {
        (call.calls_a_method || call.names_no_type)
            && (symbol.kind.is_type() || self.is_constructor(symbol))
    }

    // constraint: a message send runs the method of its selector that the receiver's class, a category of it or a
    // protocol it adopts declares (`SemaObjC::LookupMethodInObjectType`, clang/lib/Sema/SemaExprObjC.cpp:1939), and
    // records an `ObjCMethodDecl` as its callee (`ObjCMessageExpr::getMethodDecl`,
    // clang/include/clang/AST/ExprObjC.h:1350), never a C or C++ function, whose head opens with neither a method's
    // `-` or `+` nor a property's `@property`
    /// Whether `symbol` may answer `call`: any symbol a call that sends no message, and an Objective-C method or a
    /// property's accessor a send.
    fn answers_the_send(&self, call: &Call, symbol: &StoredSymbol) -> bool {
        !call.sends_a_message
            || symbol.signature.is_some_and(|head| {
                let head = self.graph.strings.resolve(head);
                head.starts_with(['-', '+']) || head.starts_with("@property")
            })
    }

    fn is_constructor(&self, symbol: &StoredSymbol) -> bool {
        self.conventions.owner_chain_separator.is_none()
            && symbol.kind == SymbolKind::Method
            && symbol.owner == Some(symbol.name)
    }

    /// Whether `symbol` is the method a construction runs: one named for its class, where the language writes a
    /// constructor so, or of the language's [`Conventions::constructor`](kartta_lang::Conventions) name.
    pub(crate) fn is_a_constructor(&self, symbol: &StoredSymbol) -> bool {
        self.is_constructor(symbol)
            || self.conventions.constructor == Some(self.graph.strings.resolve(symbol.name))
    }

    // constraint: a method call names no type, so a file it includes that offers one of the name offers it nothing, yet
    // the member another file offers is then the one left of a name shared across files, which is a guess
    fn another_include_offers_a_type(&self, call: &Call, member: SymbolAt) -> bool {
        let named = self.named(call.callee);
        call.calls_a_method
            && (self.includes(call.file).iter())
                .filter(|&&file| file != member.file)
                .flat_map(|&file| self.graph.in_file(named, file))
                .any(|&at| self.names_a_type(call, self.graph.sym(at)))
    }

    // constraint: the object a member call passes fills a method's implicit parameter, which its counts leave out, and
    // nothing of a namespace, whatever a bare call of its name passes the macro it holds; a class's counts are those of
    // its primary constructor, one of the constructors a construction may run
    const fn arguments_taken(through_a_receiver: bool, symbol: &StoredSymbol) -> (u8, u8) {
        match (through_a_receiver, symbol.kind) {
            (true, SymbolKind::Method) => (
                symbol.fewest_arguments().saturating_add(1),
                symbol.most_arguments.saturating_add(1),
            ),
            (true, SymbolKind::Namespace) => (0, 0),
            (_, SymbolKind::Class | SymbolKind::Struct) => (0, u8::MAX),
            _ => (symbol.fewest_arguments(), symbol.most_arguments),
        }
    }

    const fn takes_the_arguments(call: &Call, symbol: &StoredSymbol) -> bool {
        Self::takes_a_count(call.arguments, call.receiver.is_some(), symbol)
    }

    const fn takes_a_count(arguments: u8, through_a_receiver: bool, symbol: &StoredSymbol) -> bool {
        let (fewest, most) = Self::arguments_taken(through_a_receiver, symbol);
        arguments <= most && (arguments == 0 || arguments >= fewest)
    }

    // constraint: the receiver an extension function is called on fills its receiver parameter, which its counts leave
    // out
    /// Whether a call made through a receiver or bare, as `through_a_receiver` says, that passes `arguments` may run
    /// the definition at `at`, always where the call counts none.
    pub(crate) fn may_take(&self, at: SymbolAt, through_a_receiver: bool, arguments: u8) -> bool {
        let symbol = self.graph.sym(at);
        let is_an_extension_function = symbol.kind == SymbolKind::Function
            && !self.graph.file(at.file).parents_of(at.index).is_empty();
        if through_a_receiver && arguments > 0 && is_an_extension_function {
            return (symbol.fewest_arguments()..=symbol.most_arguments).contains(&(arguments - 1));
        }
        Self::takes_a_count(arguments, through_a_receiver, symbol)
    }

    const fn passes_too_many(call: &Call, symbol: &StoredSymbol) -> bool {
        call.arguments > Self::arguments_taken(call.receiver.is_some(), symbol).1
    }

    // constraint: a use asks the tiers as a call of `0` arguments, and a construction counts none, so a count of `0`
    // shows no call short of a definition
    const fn passes_too_few(call: &Call, symbol: &StoredSymbol) -> bool {
        call.arguments != 0
            && call.arguments < Self::arguments_taken(call.receiver.is_some(), symbol).0
    }

    // constraint: the definition a call passes too few sits as near as the one it fits, so nearness did not single that
    // one out: the count did, and code outside the graph takes what the name's definitions do not
    pub(crate) fn passes_too_few_as_near(
        &self,
        call: &Call,
        named: &[SymbolAt],
        confidence: u8,
    ) -> bool {
        let caller = self.graph.file(call.file);
        self.overloads_can_lie_outside(call, named)
            && named.iter().any(|&at| {
                let file = self.graph.file(at.file);
                let symbol = self.graph.sym(at);
                let as_near = if confidence == confidence::SAME_DIR {
                    file.dir == caller.dir
                } else {
                    file.parent_dir == caller.parent_dir
                };
                as_near
                    && self.is_call_target(symbol)
                    && self.is_of_the_call_s_form(call, symbol.kind)
                    && Self::passes_too_few(call, symbol)
            })
    }

    pub(crate) fn call_targets<'a>(
        &'a self,
        call: &'a Call,
        candidates: impl Iterator<Item = SymbolAt> + Clone + 'a,
    ) -> impl Iterator<Item = SymbolAt> + Clone + 'a {
        let caller = call.caller_at();
        let scope = self.holder(caller).unwrap_or(caller);
        candidates.filter(move |&at| self.is_candidate_in((scope, call), at))
    }

    pub(crate) fn free_target(
        &self,
        call: &Call,
        candidates: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        self.call_targets(call, candidates)
            .find(|&at| self.graph.sym(at).owner.is_none())
    }

    fn pick(
        &self,
        pick: Pick<'_>,
        candidates: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        match pick {
            Pick::FreeTarget(call) => self.free_target(call, candidates),
            // constraint: a use writes no parenthesis after the name, and without one the name of a shader's macro
            // invokes nothing (DXC `Lex/Preprocessor.cpp:659`); a Python module gives a name a value beside a function
            // or a class of it most often to hold the place of that definition, `Flag = None` above `class Flag`
            Pick::PackageLevel => {
                let mut admitted = candidates.filter(|&at| {
                    self.is_package_level(at)
                        && (self.conventions.value_uses != ValueUses::ImportedThenReached
                            || self.graph.sym(at).kind != SymbolKind::Macro)
                });
                if self.modules_are_namespaces() {
                    admitted.min_by_key(|&at| is_value(self.graph.sym(at).kind))
                } else {
                    admitted.next()
                }
            }
        }
    }

    fn is_package_level(&self, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        symbol.owner.is_none() && is_call_target_symbol(symbol) && self.holder(at).is_none()
    }

    fn declared_in(&self, candidates: &Candidates<'_>, dir: Str) -> Vec<SymbolAt> {
        candidates
            .in_dir(self.graph, dir)
            .iter()
            .copied()
            .filter(|&at| !self.graph.flags(at).is_test() && self.holder(at).is_none())
            .collect()
    }

    // constraint: a directory can hold a package and its external test package, and a package's test files are
    // compiled only with its tests, so a caller sees the package its own file declares, test files only from a test
    fn in_package_of(&self, candidates: &Candidates<'_>, caller: SymbolAt) -> Vec<SymbolAt> {
        let file = self.graph.file(caller.file);
        let test = self.graph.sym(caller).flags.is_test();
        candidates
            .in_dir(self.graph, file.dir)
            .iter()
            .copied()
            .filter(|&at| {
                let symbol = self.graph.sym(at);
                (test || !symbol.flags.is_test())
                    && self.graph.file(at.file).package == file.package
                    && self.holder(at).is_none()
            })
            .collect()
    }

    pub(crate) fn includes(&self, file: u32) -> Rc<[u32]> {
        derived(&self.includes, file, || {
            let held = self.graph.file(file);
            let imported = (held.bindings.iter()).filter_map(|&binding| {
                match self.graph.files_of_type(file, binding)[..] {
                    [one] => Some(one),
                    _ => None,
                }
            });
            let mut slots: Vec<u32> = (held.includes.iter())
                .filter_map(|&target| self.graph.slot_of(target))
                .chain(imported)
                .collect();
            slots.sort_unstable_by_key(|&slot| self.graph.path_rank(slot));
            slots.dedup();
            slots.into()
        })
    }

    // constraint: a C# using directive is not transitive, it affects the compilation unit it stands in alone, standard
    // `basic-concepts.md`:688
    pub(crate) fn closure(&self, file: u32) -> Rc<[u32]> {
        derived(&self.closures, file, || {
            if self.conventions.namespace_types == NamespaceTypes::Enclosing {
                let mut reached = [&*self.includes(file), &[file]].concat();
                reached.sort_unstable();
                return reached.into();
            }
            let directory = (self.conventions.include_lookup
                == IncludeLookup::StartingDirectoryFirst)
                .then(|| {
                    let path = self.graph.strings.resolve(self.graph.file(file).path);
                    &path[..path.len() - path::base(path).len()]
                });
            let mut visited: HashSet<u32, FixedState> = HashSet::default();
            visited.insert(file);
            let mut pending = vec![file];
            while let Some(current) = pending.pop() {
                let directory = directory.filter(|_| current != file);
                let includes = self.includes(current);
                pending.extend(
                    includes
                        .iter()
                        .map(|&included| self.include_seen_from(directory, current, included))
                        .filter(|&included| visited.insert(included)),
                );
            }
            let mut closure: Vec<u32> = visited.into_iter().collect();
            closure.sort_unstable();
            closure.into()
        })
    }

    // constraint: the DSHL compiler searches the include paths of a configuration in their order
    // (`prog/tools/ShaderCompiler2/main.cpp:839-867` in the Dagor Engine), and an HLSL include beside the file that
    // writes it before them (`codeBlocks.cpp:746-756`). The graph reads no configuration, so this relies on one that
    // lists the directory of the starting file first. An include that the starting file writes stands as resolved: a
    // copy beside that file is the nearest, which the resolver takes unless the configurations it reads find another
    /// The file that `resolved`, the file an include of `writer` resolved to, stands for in what a file of `directory`
    /// reaches, as [`IncludeLookup::StartingDirectoryFirst`] says; `resolved` itself with no `directory`, which ends
    /// in its `/` and is empty for the root.
    fn include_seen_from(&self, directory: Option<&str>, writer: u32, resolved: u32) -> u32 {
        let Some(directory) = directory else {
            return resolved;
        };
        let included = self.graph.file(resolved);
        if self.graph.file(writer).dir == included.dir {
            return resolved;
        }
        let strings = &self.graph.strings;
        let name = path::base(strings.resolve(included.path));
        (strings.get(&format!("{directory}{name}")))
            .and_then(|own| self.graph.slot_of(own))
            .unwrap_or(resolved)
    }

    /// Whether `target` is `file` or a file `file` reaches through its includes, however deep.
    pub(crate) fn reaches(&self, file: u32, target: u32) -> bool {
        self.closure(file).binary_search(&target).is_ok()
    }

    pub(crate) fn sees(&self, file: u32, at: SymbolAt) -> bool {
        self.seen_from(file, at).is_some()
    }

    /// How sure a name `file` spells is to mean the definition at `at`, by how the file sees it: its own definitions,
    /// where a package is a directory those of its package, and those of the files it includes, the nearest first;
    /// `None` where it does not see it.
    pub(crate) fn seen_from(&self, file: u32, at: SymbolAt) -> Option<u8> {
        if file == at.file {
            Some(confidence::SAME_FILE)
        } else if self.conventions.directory_packages
            && self.graph.file(file).dir == self.graph.file(at.file).dir
        {
            Some(confidence::PACKAGE)
        } else if self.includes(file).contains(&at.file) {
            Some(confidence::INCLUDE)
        } else {
            None
        }
    }

    pub(crate) fn canonical(&self, at: SymbolAt) -> SymbolAt {
        derived(&self.canonical, at, || {
            self.linked_definition(at).unwrap_or(at)
        })
    }

    // constraint: where includes paste text in place, a definition the declaration's own file reaches, as in an inline
    // implementation header a class header includes at its end, is in every translation unit that declares it; of
    // several definitions either way none is meant, a platform's conditional alternatives or a library's copies most
    // often; test code is built apart, so a declaration outside it is in no translation unit that defines it in a test
    fn linked_definition(&self, declaration: SymbolAt) -> Option<SymbolAt> {
        let callable = self
            .graph
            .file(declaration.file)
            .callable(declaration.index)?;
        if callable.role != CallableRole::Declaration {
            return None;
        }
        let pasted = self.conventions.include_reach == IncludeReach::Transitive;
        let in_test = self.graph.sym(declaration).flags.is_test();
        let mut definitions = self
            .graph
            .occurrences(callable.key)
            .iter()
            .filter(|occurrence| occurrence.role == CallableRole::Definition)
            .map(|occurrence| occurrence.at)
            .filter(|&definition| in_test || !self.graph.sym(definition).flags.is_test())
            .filter(|definition| {
                self.reaches(definition.file, declaration.file)
                    || (pasted && self.reaches(declaration.file, definition.file))
            });
        let definition = definitions.next()?;
        definitions.next().is_none().then_some(definition)
    }

    pub(crate) fn declarations(&self, definition: SymbolAt) -> Rc<[SymbolAt]> {
        derived(&self.declarations, definition, || {
            if self.conventions.owner_chain_separator.is_none() && self.bare_call_reaches_members()
            {
                self.linked_declarations(definition).into()
            } else {
                Rc::from([])
            }
        })
    }

    fn linked_declarations(&self, definition: SymbolAt) -> Vec<SymbolAt> {
        let Some(callable) = self.graph.file(definition.file).callable(definition.index) else {
            return Vec::new();
        };
        if callable.role != CallableRole::Definition {
            return Vec::new();
        }
        self.graph
            .occurrences(callable.key)
            .iter()
            .filter(|occurrence| occurrence.role == CallableRole::Declaration)
            .map(|occurrence| occurrence.at)
            .filter(|&declaration| self.canonical(declaration) == definition)
            .collect()
    }

    pub(crate) fn constructor_types(&self, at: SymbolAt) -> Option<Rc<[SymbolAt]>> {
        derived(&self.constructor_types, at, || {
            self.is_constructor(self.graph.sym(at))
                .then(|| self.seen_types(at).into())
        })
    }

    fn seen_types(&self, constructor: SymbolAt) -> Vec<SymbolAt> {
        let viewers: Vec<u32> = std::iter::once(constructor.file)
            .chain(self.declarations(constructor).iter().map(|at| at.file))
            .collect();
        let sees = |viewer: u32, ty: SymbolAt| {
            self.graph.file(ty.file).dir == self.graph.file(viewer).dir
                || self.reaches(viewer, ty.file)
        };
        self.named(self.graph.sym(constructor).name)
            .iter()
            .copied()
            .filter(|&ty| {
                self.graph.sym(ty).kind.is_type() && viewers.iter().any(|&viewer| sees(viewer, ty))
            })
            .collect()
    }

    pub(crate) fn stands_for_its_type(&self, at: SymbolAt) -> bool {
        self.constructor_types(at)
            .is_some_and(|types| types.is_empty())
    }

    pub(crate) fn is_one_callable(
        &self,
        first: SymbolAt,
        mut others: impl Iterator<Item = SymbolAt>,
    ) -> bool {
        let callable = self.canonical(first);
        others.all(|at| self.canonical(at) == callable)
    }

    fn bindings(&self, file: u32) -> Rc<Bindings> {
        derived(&self.bindings, file, || Rc::new(self.read_bindings(file)))
    }

    fn read_bindings(&self, file: u32) -> Bindings {
        let mut bindings = Bindings::default();
        let default = self.graph.strings.get(ImportBinding::DEFAULT_EXPORT);
        for binding in &self.graph.file(file).bindings {
            match binding.alias.map(|alias| self.graph.strings.resolve(alias)) {
                Some("_") if !self.modules_are_namespaces() => continue,
                Some(".") => {
                    match binding.target_dir {
                        Some(dir) => bindings.dot_dirs.push(dir),
                        None => bindings.dot_names.push(binding.last_segment),
                    }
                    continue;
                }
                _ => {}
            }
            if self.modules_are_namespaces()
                && let (Some(name), Some(_)) = (binding.alias, binding.target_dir)
            {
                bindings.items.push((None, name, Import::of(*binding)));
                continue;
            }
            // constraint: a default import binds the value its module exports as `default`, never the module, so no
            // member is reached through it
            if let Some(name) = binding.alias
                && Some(binding.last_segment) == default
                && let Some(module) = binding.target_dir.and_then(|file| self.graph.slot_of(file))
            {
                bindings.defaults.push((name, module));
                continue;
            }
            let name = binding.alias.unwrap_or_else(|| {
                binding
                    .target_dir
                    .and_then(|dir| self.package_name(dir))
                    .unwrap_or(binding.last_segment)
            });
            let mut target = binding.target_dir;
            match self.graph.files_of_type(file, *binding)[..] {
                [] => {}
                [one] => target = Some(self.graph.file(one).path),
                _ => continue,
            }
            // constraint: a script alias names the file its `require` resolved to, which a module name cannot, since
            // two files can share one or declare none; the name stays bound so that no tier below answers it
            if self.reads_modules()
                && let Some(module) = target.and_then(|file| self.graph.slot_of(file))
            {
                bindings.required.push((name, module));
                target = None;
            }
            bindings.named.retain(|held| held.name != name);
            bindings.named.push(NamedImport {
                name,
                target,
                source: binding.last_segment,
                is_aliased: binding.alias.is_some(),
            });
            bindings.modules |= target.is_some_and(|target| self.graph.slot_of(target).is_some());
        }
        bindings.items.extend(
            (self.graph.local_bindings(file).iter()).map(|&(scope, binding)| {
                let name = binding.alias.unwrap_or(binding.last_segment);
                (Some(scope), name, Import::of(binding))
            }),
        );
        bindings.required.extend(
            (self.includes(file).iter()).filter_map(|&slot| Some((self.module_name(slot)?, slot))),
        );
        bindings
    }

    // constraint: the compiler names a script file with no module clause for the `require` that reaches it, whose last
    // component is the stem of the file it finds; the graph keeps no directive kind, so an `include` names one too, and
    // no other language's include names a module
    fn module_name(&self, slot: u32) -> Option<Str> {
        let file = self.graph.file(slot);
        file.package.or_else(|| {
            if !self.reads_modules() {
                return None;
            }
            let name = path::base(self.graph.strings.resolve(file.path));
            self.graph
                .strings
                .get(name.rsplit_once('.').map_or(name, |(stem, _)| stem))
        })
    }

    // constraint: a script module is the file that declares it, so a qualifier no import binds names the module of a
    // file its own file requires; code that compiles qualifies no definition the module keeps private
    fn required_definition(
        &self,
        file: u32,
        (qualifier, name): (Str, Str),
        pick: Pick<'_>,
    ) -> Option<SymbolAt> {
        let module = self.required_module(file, qualifier)?;
        self.pick(
            pick,
            self.graph.in_file(self.named(name), module).iter().copied(),
        )
    }

    fn required_module(&self, file: u32, qualifier: Str) -> Option<u32> {
        (self.bindings(file).required.iter())
            .find(|&&(declared, _)| declared == qualifier)
            .map(|&(_, module)| module)
    }

    // constraint: daslang looks `mod::f` up through `mod` and what it requires publicly, never through the caller, so a
    // module one file declares answers the call or nothing answers it, whether the caller's `require` or another's
    // brought the module; of two declarers neither is known to be the one a call reaches
    fn declared_module(&self, file: u32, qualifier: Str) -> Option<u32> {
        if !self.reads_modules() || self.graph.file(file).package == Some(qualifier) {
            return None;
        }
        let mut modules = (self.named(qualifier).iter())
            .filter(|&&at| self.graph.sym(at).kind == SymbolKind::Namespace);
        let module = modules.next()?.file;
        modules.next().is_none().then_some(module)
    }

    fn reads_modules(&self) -> bool {
        self.conventions.bare_receivers == BareReceivers::Modules
    }

    fn package_name(&self, dir: Str) -> Option<Str> {
        self.graph
            .package_files(dir)
            .iter()
            .find_map(|&slot| self.graph.file(slot).package_stamp())
    }

    pub(crate) fn binding(&self, file: u32, name: Str) -> Option<ImportedDir> {
        self.binding_and_source(file, name).map(|(dir, _)| dir)
    }

    fn binding_and_source(&self, file: u32, name: Str) -> Option<(ImportedDir, Str)> {
        self.named_import(file, name)
            .map(|import| (import.target, import.source))
    }

    fn named_import(&self, file: u32, name: Str) -> Option<NamedImport> {
        (self.bindings(file).named.iter())
            .find(|import| import.name == name)
            .copied()
    }

    // constraint: Python binds a name an import in a function takes in that function alone, for it and for what is
    // nested in it (`Doc/reference/executionmodel.rst` of cpython, Resolution of names), and a name of the module for
    // every other use and for a file that imports it; a module binding beside an item is the submodule that a
    // from-import takes only where the package holds no attribute of its name (`_PyEval_ImportFrom`,
    // `Python/ceval.c:3172`)
    /// What the imports of `file` bind `name` to where the code of `site` reads it, or for another file where no site
    /// does.
    fn imports_of(&self, file: u32, site: Option<SymbolAt>, name: Str) -> Imports {
        let bindings = self.bindings(file);
        let items_in = |scope: Option<u32>| {
            (bindings.items.iter())
                .filter(move |&&(held_in, held, _)| held == name && held_in == scope)
                .map(|&(_, _, import)| import)
        };
        let in_a_body = std::iter::successors(site, |&site| self.local_scope(site))
            .map(|site| items_in(Some(site.index)).collect())
            .find(|bound: &Vec<Import>| !bound.is_empty());
        if let Some(bound) = in_a_body {
            return Imports {
                bound,
                in_a_body: true,
            };
        }
        let mut bound: Vec<Import> = items_in(None).collect();
        if let Some((module, source)) = self.binding_and_source(file, name)
            && (bound.is_empty() || module.is_none())
        {
            let item = (!self.modules_are_namespaces()).then_some(source);
            bound.push(Import { module, item });
        }
        Imports {
            bound,
            in_a_body: false,
        }
    }

    /// Whether an import in the body of `site` itself binds `name` to an item.
    pub(crate) fn imports_in_its_body(&self, site: SymbolAt, name: Str) -> bool {
        let is_one = |&(scope, bound, _): &(Option<u32>, Str, Import)| {
            scope == Some(site.index) && bound == name
        };
        self.graph.has_bindings(site.file) && self.bindings(site.file).items.iter().any(is_one)
    }

    /// Whether imports in a body around `site` alone bind `name`, and to code outside the graph.
    fn a_body_imports_from_outside(&self, site: SymbolAt, name: Str) -> bool {
        if self.graph.local_bindings(site.file).is_empty() {
            return false;
        }
        let imports = self.imports_of(site.file, Some(site), name);
        imports.in_a_body && !imports.name_an_item()
    }

    pub(crate) const fn modules_are_namespaces(&self) -> bool {
        matches!(self.conventions.module_members, ModuleMembers::Reached(_))
    }

    // constraint: an import under an alias that names a file names an item that file holds, as a Rust `use … as` or an
    // ECMAScript import specifier does (`spec.html:29797-29803`), never the module, and so does a Rust one of a
    // capitalised name, a type, so no member written on the name is one the file holds at its top level
    fn module_binding(&self, file: u32, name: Str) -> Option<(ImportedDir, Str)> {
        self.named_import(file, name)
            .filter(|import| {
                !self.imports_a_type(name)
                    && (!import.is_aliased
                        || (import.target)
                            .and_then(|target| self.graph.slot_of(target))
                            .is_none())
            })
            .map(|import| (import.target, import.source))
    }

    fn imports_a_type(&self, name: Str) -> bool {
        self.conventions.member_calls == MemberCalls::ModulePaths
            && (self.graph.strings.resolve(name))
                .starts_with(|first: char| first.is_ascii_uppercase())
    }

    // constraint: the type a file means by a name written there: one its top level declares, else the one its `use`
    // names, followed through the re-exports of the module the path reaches; a name only a glob of the file brings
    // stays unread, as the file may write another through a path
    pub(crate) fn imported_type(&self, file: u32, name: Str) -> Option<SymbolAt> {
        derived(&self.types_named, (file, name), || {
            self.type_declared_in(file, name).or_else(|| {
                let (target, source) = self.binding_and_source(file, name)?;
                self.type_in_module((self.graph.slot_of(target?)?, source), &mut Vec::new())
            })
        })
    }

    // constraint: the type an `impl` written in a file is of, by the name it spells: the one the file means by it, else
    // the one the file's globs bring, as `use super::*` does beside a module's struct
    pub(crate) fn implemented_type(&self, file: u32, name: Str) -> Option<SymbolAt> {
        (self.imported_type(file, name))
            .or_else(|| self.type_in_module((file, name), &mut Vec::new()))
    }

    pub(crate) fn type_declared_in(&self, module: u32, name: Str) -> Option<SymbolAt> {
        (self.graph.in_file(self.named(name), module).iter().copied())
            .find(|&at| self.graph.sym(at).kind.is_type() && self.declared_at_top_level(at))
    }

    // constraint: an item or a named import of a module shadows a glob's (rust-reference
    // `src/items/use-declarations.md:285`), so a name one binds to nothing the tree holds is answered by no glob, and a
    // name two globs bring is one only where both bring the same item (`src/names/name-resolution.md:195`), which the
    // second finds visited
    fn type_in_module(
        &self,
        (module, name): (u32, Str),
        visited: &mut Vec<(u32, Str)>,
    ) -> Option<SymbolAt> {
        if visited.contains(&(module, name)) {
            return None;
        }
        visited.push((module, name));
        if let Some(declared) = self.type_declared_in(module, name) {
            return Some(declared);
        }
        if let Some((target, source)) = self.binding_and_source(module, name) {
            let target = target.and_then(|target| self.graph.slot_of(target))?;
            return self.type_in_module((target, source), visited);
        }
        let mut unique = None;
        for &target in &self.bindings(module).dot_dirs {
            let Some(at) = (self.graph.slot_of(target))
                .and_then(|target| self.type_in_module((target, name), visited))
            else {
                continue;
            };
            if unique.replace(at).is_some() {
                return None;
            }
        }
        unique
    }

    pub(crate) fn dot_imported_dirs(&self, file: u32) -> Vec<Str> {
        self.bindings(file).dot_dirs.clone()
    }

    pub(crate) fn is_unbound_namespace(&self, at: SymbolAt) -> bool {
        self.conventions.namespace_calls == NamespaceCalls::Unbound
            && self.graph.sym(at).kind == SymbolKind::Namespace
    }

    /// The definition `call` binds, or `None` for a construction of a type no constructor makes, which calls nothing
    /// and is none of the calls that bound nothing: a construction of a file whose calls name no type, recorded on the
    /// type it spells with no method mark, among them.
    pub(crate) fn resolve_call(&self, call: &Call) -> Result<Option<Bound>, Miss> {
        if call.names_no_type && call.receiver.is_some() && !call.calls_a_method {
            return Ok(None);
        }
        let bound = self.bind_call(call)?;
        Ok((!self.constructs_no_class(bound.0)).then_some(bound))
    }

    fn bind_call(&self, call: &Call) -> Result<Bound, Miss> {
        let through;
        let constant = self.constant_value(call);
        let call = match constant {
            ConstantValue::Holds(class, on_a_class) => {
                through = Call {
                    receiver: Some(self.graph.strings.get(class).ok_or(Miss::NotAdmitted)?),
                    on_a_class,
                    ..*call
                };
                &through
            }
            ConstantValue::NoValueType | ConstantValue::Untold => call,
        };
        let by_name = self.resolve_by_tiers(call).and_then(|(at, tier)| {
            (!self.is_out_of_a_call_s_name(call, at))
                .then_some((at, tier))
                .ok_or(Miss::NotAdmitted)
        });
        let resolved = (self.extension(call, by_name.ok()))
            .unwrap_or(by_name)
            .and_then(|(at, confidence)| {
                if self.is_unbound_namespace(at) || !self.constant_receiver_reaches(call, at) {
                    Err(Miss::NotAdmitted)
                } else if matches!(constant, ConstantValue::Untold)
                    || self.writes_on_a_value(call)
                    || self.own_member_on_a_field(call, at)
                    || (confidence == confidence::SAME_FILE
                        && self.sends_to_another_class(call, at))
                    || self.arguments_turn_the_file_s_own_away(call, (at, confidence))
                {
                    Ok((at, confidence::FIRST_PARTY))
                } else {
                    Ok((at, confidence))
                }
            });
        let made_may_decide = match resolved {
            Ok((at, _)) => self.graph.sym(at).flags.is_made(),
            Err(miss) => miss == Miss::Ambiguous && self.names_a_made_definition(call.callee),
        };
        if !self.written_only
            && made_may_decide
            && let bound @ Ok(_) = self
                .written
                .get_or_init(|| Box::new(Self::of(self.graph, true)))
                .bind_call(call)
        {
            return bound;
        }
        resolved
            .and_then(|(at, confidence)| {
                if !self.graph.sym(at).flags.is_made() {
                    self.built_with(call.file, (at, confidence))
                        .ok_or(Miss::NotAdmitted)
                } else if confidence < confidence::SAME_DIR {
                    Err(Miss::Ambiguous)
                } else {
                    Ok((at, confidence.min(confidence::MADE)))
                }
            })
            .map(|bound| self.below_a_tied_overload(call, bound))
    }

    // constraint: a constructor initializes an object of a class alone, and an object of another type, default-,
    // list- or direct-initialized or made by a type conversion, is initialized by no call (C++ draft
    // `source/declarations.tex:5147`-`:5167`, [dcl.init.general], `:6694`, [dcl.init.list], and
    // `source/expressions.tex:4251`, [expr.type.conv]); a typedef names the type it aliases and no new one
    // (`source/declarations.tex:772`, [dcl.typedef])
    /// Whether `at`, the definition a call binds, is a type no constructor makes under
    /// [`TypeConstructions::ClassesOnly`]: an enumeration, or an alias of no class.
    fn constructs_no_class(&self, at: SymbolAt) -> bool {
        self.conventions.type_constructions == TypeConstructions::ClassesOnly
            && self.names_no_class(at, &mut Vec::new())
    }

    /// Whether the type at `at` is an enumeration, or an alias whose value type is one empty path or names only types
    /// of these two; an alias in `passed`, the chain of aliases that led to it, is neither.
    fn names_no_class(&self, at: SymbolAt, passed: &mut Vec<SymbolAt>) -> bool {
        match self.graph.sym(at).kind {
            SymbolKind::Enum => true,
            SymbolKind::TypeAlias if !passed.contains(&at) => {
                passed.push(at);
                let no_class = self.alias_names_no_class(at, passed);
                passed.pop();
                no_class
            }
            _ => false,
        }
    }

    /// Whether the value type of the alias at `at` is one empty path or names only enumerations and aliases of no
    /// class, `passed` holding the chain of aliases that led to it.
    fn alias_names_no_class(&self, at: SymbolAt, passed: &mut Vec<SymbolAt>) -> bool {
        let strings = &self.graph.strings;
        let Some(types) = self.graph.file(at.file).value_types(at.index) else {
            return false;
        };
        let written = strings.resolve(types);
        if written.is_empty() {
            return true;
        }
        let last = written
            .rsplit(QUALIFIER_SEPARATORS)
            .next()
            .unwrap_or(written);
        let Some(name) = strings.get(last) else {
            return false;
        };
        let named = self.spelled_types(at, written, self.named(name));
        !named.is_empty() && named.iter().all(|&at| self.names_no_class(at, passed))
    }

    // constraint: an unqualified name is looked up in the scope around its use, then in each scope around that, and a
    // qualified one in the scope it names (C++ draft `source/basic.tex:2005`, [basic.lookup.unqual], and `:2386`,
    // [basic.lookup.qual.general]), so a namesake of another namespace is no type the spelling names; an alias is
    // declared after its type is read (`:1271`, [basic.scope.pdecl]), so the alias is no type its own spelling names
    /// The types of `named` other than the alias at `alias` that `written`, its value type, names: those of the
    /// qualified name it spells from the nearest scope around the alias that holds one, else every such type.
    fn spelled_types<'n>(
        &self,
        alias: SymbolAt,
        written: &str,
        named: &'n [SymbolAt],
    ) -> Cow<'n, [SymbolAt]> {
        let is_type = |at: &SymbolAt| self.graph.sym(*at).kind.is_type();
        let (rooted, written) = written
            .strip_prefix("::")
            .map_or((false, written), |rest| (true, rest));
        let mut scope = if rooted {
            ""
        } else {
            self.graph.enclosing_scope(alias, "::").unwrap_or("")
        };
        loop {
            let spelled = kept(named, |at| {
                let qualified = self
                    .graph
                    .strings
                    .resolve(self.graph.sym(*at).qualified_name);
                *at != alias && is_type(at) && spelled_in(qualified, written, scope)
            });
            if !spelled.is_empty() {
                return spelled;
            }
            if scope.is_empty() {
                return kept(named, |at| *at != alias && is_type(at));
            }
            scope = scope.rsplit_once("::").map_or("", |(outer, _)| outer);
        }
    }

    // constraint: overloads of a name in one file differ in their parameters' types, which pick the one a call runs, so
    // where the types the call records pick none, the first that takes its count is no likelier than another that does;
    // a count of none passes no argument, so it picks the overload that requires none
    /// `bound`, or the overload beside it that `call` binds instead: the one the types of its arguments select, else,
    /// below the tier of a tie where another takes its count, the one that requires no argument for a count of none,
    /// and a method that extends no type ahead of an extension method to which the call passes the extended value as an
    /// argument.
    fn below_a_tied_overload(&self, call: &Call, (at, confidence): Bound) -> Bound {
        if !matches!(self.conventions.twins, Twins::Overloads) {
            return (at, confidence);
        }
        let symbol = self.graph.sym(at);
        let taking = (self
            .graph
            .in_file(self.named(symbol.name), at.file)
            .iter()
            .copied())
        .filter(|&other| {
            other != at
                && self.graph.sym(other).qualified_name == symbol.qualified_name
                && self.is_candidate(call, other)
                && Self::arguments_taken(call.receiver.is_some(), self.graph.sym(other)).0
                    <= call.arguments
                && (call.receiver.is_some() || !self.is_explicit(other))
        });
        let takes_it = Self::arguments_taken(call.receiver.is_some(), symbol).0 <= call.arguments;
        let every = (takes_it.then_some(at).into_iter()).chain(taking.clone());
        if every.clone().nth(1).is_some()
            && let Some(selected) = self.selected_overload(call, every)
        {
            return (selected, confidence);
        }
        let tied = confidence.min(confidence::INCLUDE);
        if let Some(taking_over) = self.overload_handed_on(call, symbol, taking.clone()) {
            return (taking_over, tied);
        }
        if self.passes_the_extended(call, at)
            && let Some(plain) =
                (taking.clone()).find(|&other| !self.passes_the_extended(call, other))
        {
            return (plain, tied);
        }
        let mut taking = taking;
        let Some(first) = taking.next() else {
            return (at, confidence);
        };
        if takes_it {
            (at, tied)
        } else if taking.next().is_none() {
            (first, confidence)
        } else {
            (first, tied)
        }
    }

    // constraint: an explicit implementation most often hands its own parameters on to a method of its name, and a
    // method of other parameter types does not take them
    /// The overload of `others` that `call` hands on to instead of `bound`: the one that writes its parameters as the
    /// explicit implementation that makes the call by its own bare name does, where `bound` does not.
    fn overload_handed_on(
        &self,
        call: &Call,
        bound: &StoredSymbol,
        mut others: impl Iterator<Item = SymbolAt>,
    ) -> Option<SymbolAt> {
        let caller = self.graph.sym(call.caller_at());
        let hands_on = call.receiver.is_none()
            && caller.name == call.callee
            && self.is_explicit(call.caller_at());
        (hands_on && !self.are_written_alike(caller, bound))
            .then(|| others.find(|&at| self.are_written_alike(caller, self.graph.sym(at))))
            .flatten()
    }

    /// The definitions beside `bound` that `call` reaches too, as the language's [`Twins`] say, and the tier it reaches
    /// them at.
    pub(crate) fn twins(&self, call: &Call, bound: Bound) -> (Vec<SymbolAt>, u8) {
        let beside = match self.conventions.twins {
            Twins::Every => self.twins_in_reach(call, bound),
            Twins::Package(built_apart) => self.package_twins(built_apart, call.file, bound),
            Twins::Overloads => return self.constructors_run(call, bound),
            _ if self.conventions.include_reach == IncludeReach::Transitive => {
                Vec::from_iter(self.definition_past_a_conditional(call, bound.0))
            }
            _ => Vec::new(),
        };
        (beside, bound.1)
    }

    // constraint: a construction runs the constructor of its class that overload resolution picks among those its
    // arguments apply to, C# standard `expressions.md`:3169, javac `Resolve.java`:2929 and Kotlin specification
    // `overload-resolution.md`:114 and :389, by the arguments' types, so where those a call records select none,
    // several that take its count of arguments tie as overloads do; a Kotlin or C# primary constructor is one of them,
    // Kotlin specification `declarations.md`:181 and C# standard `classes.md`:6054, and no symbol of its own
    // constraint: a container runs the constructor with the most parameters it can satisfy, which no call writes,
    // Microsoft.Extensions.DependencyInjection `CallSiteFactory.cs`:560-626 at v10.0.1, so every constructor ties
    // shortcut: a primary constructor whose one parameter is an array of any count reads as none, the default counts;
    // the measured trees declare 3 such, none in a class with another constructor
    /// The constructors a construction of `bound`, a class or a struct, runs: the one of the class that the types of
    /// the call's arguments select, else those that take its count of arguments, or every one where a container makes
    /// the call, at the tier that bound the class, or at the include tier at most where several do, its primary
    /// constructor among them, which the class stands for. A construction passes no object, whatever receiver spells
    /// the class.
    fn constructors_run(&self, call: &Call, (class, confidence): Bound) -> (Vec<SymbolAt>, u8) {
        let symbol = self.graph.sym(class);
        if !matches!(symbol.kind, SymbolKind::Class | SymbolKind::Struct) {
            return (Vec::new(), confidence);
        }
        let run: Vec<SymbolAt> = self.constructors_taking(call, symbol).collect();
        let counts = (symbol.fewest_arguments(), symbol.most_arguments);
        let primary = counts != (0, u8::MAX)
            && (call.made_by_a_container || (counts.0..=counts.1).contains(&call.arguments));
        if run.len() + usize::from(primary) < 2 {
            return (run, confidence);
        }
        let every = run.iter().copied().chain(primary.then_some(class));
        if !call.made_by_a_container
            && let Some(selected) = self.selected_overload(call, every)
        {
            let selected = Some(selected).filter(|&at| at != class);
            return (selected.into_iter().collect(), confidence);
        }
        (run, confidence.min(confidence::INCLUDE))
    }

    /// The constructors that `class` declares apart from its head and that take `call`'s count of arguments, or every
    /// one where a container makes the call.
    fn constructors_taking(
        &self,
        call: &Call,
        class: &StoredSymbol,
    ) -> impl Iterator<Item = SymbolAt> {
        (self.named(class.name).iter().copied()).filter(move |&at| {
            let constructor = self.graph.sym(at);
            self.is_constructor(constructor)
                && (call.made_by_a_container
                    || (constructor.fewest_arguments()..=constructor.most_arguments)
                        .contains(&call.arguments))
                && self.class_of(at).is_some_and(|owner| {
                    self.graph.sym(owner).qualified_name == class.qualified_name
                })
        })
    }

    /// Whether the definition at `at` is a class with a constructor that takes `call`'s count of arguments, or one
    /// whose head records no count.
    fn may_construct(&self, call: &Call, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        symbol.kind == SymbolKind::Class
            && ((symbol.fewest_arguments()..=symbol.most_arguments).contains(&call.arguments)
                || self.constructors_taking(call, symbol).next().is_some())
    }

    // constraint: where includes paste text in place, a translation unit holds one definition of a callable, so a
    // definition of `bound`'s callable in a file that reaches `bound`'s file is compiled only where a conditional
    // leaves `bound` out, as a header's stub under one configuration beside the source file that defines the function;
    // of several such definitions none is meant, each a platform's own most often, and test code is built apart
    fn definition_past_a_conditional(&self, call: &Call, bound: SymbolAt) -> Option<SymbolAt> {
        let in_test = self.graph.flags(call.caller_at()).is_test();
        derived(&self.past_a_conditional, (bound, in_test), || {
            self.find_past_a_conditional(bound, in_test)
        })
    }

    fn find_past_a_conditional(&self, bound: SymbolAt, in_test: bool) -> Option<SymbolAt> {
        let symbol = self.graph.sym(bound);
        let key = match self.graph.file(bound.file).callable(bound.index) {
            Some(callable) if callable.role == CallableRole::Definition => Some(callable.key),
            Some(_) => return None,
            None if symbol.exported() => return None,
            None => None,
        };
        let mut defined = self.named(symbol.name).iter().copied().filter(|&at| {
            let other = self.graph.sym(at);
            at.file != bound.file
                && (in_test || !other.flags.is_test())
                && other.qualified_name == symbol.qualified_name
                && other.kind == symbol.kind
                && (self.graph.file(at.file).callable(at.index)).is_some_and(|callable| {
                    callable.role == CallableRole::Definition
                        && key.is_none_or(|key| key == callable.key)
                })
                && self.reaches(at.file, bound.file)
        });
        let first = defined.next()?;
        defined.next().is_none().then_some(first)
    }

    /// The definitions beside `bound` that a use in `file` reaches too, as a call does where a package holds them; a
    /// use of a definition with twins in a file reaches that one alone.
    pub(crate) fn use_twins(&self, file: u32, bound: Bound) -> Vec<SymbolAt> {
        match self.conventions.twins {
            Twins::Package(built_apart) => self.package_twins(built_apart, file, bound),
            _ => Vec::new(),
        }
    }

    fn package_twins(&self, built_apart: BuiltApart, file: u32, bound: Bound) -> Vec<SymbolAt> {
        if bound.0.file == file || !Self::stands_for_a_package(bound) {
            return Vec::new();
        }
        (self.declarations_of(file, bound.0))
            .filter(|&at| at != bound.0 && !self.apart(built_apart, file, at.file))
            .collect()
    }

    fn apart(&self, built_apart: BuiltApart, file: u32, other: u32) -> bool {
        match (
            self.graph.build_constraint(file),
            self.graph.build_constraint(other),
        ) {
            (None, None) => false,
            (one, other) => (built_apart.0)(one.unwrap_or_default(), other.unwrap_or_default()),
        }
    }

    // constraint: a tier below the import's, the package's and the receiver's does not know the name is the package's,
    // and a file's own declaration is the one it is built with
    const fn stands_for_a_package((_, confidence): Bound) -> bool {
        matches!(
            confidence,
            confidence::IMPORT | confidence::PACKAGE | confidence::RECEIVER
        )
    }

    /// Whether a definition is one of `bound`'s qualified name, kind and holder in its package that `file` sees.
    fn alike(&self, file: u32, bound: SymbolAt) -> impl Fn(&SymbolAt) -> bool {
        let symbol = self.graph.sym(bound);
        let dir = self.graph.file(bound.file).dir;
        let held = self.graph.file(file).symbols.first();
        let sees_tests = held.is_some_and(|symbol| symbol.flags.is_test());
        let holder = self.holder(bound);
        move |&at| {
            let other = self.graph.sym(at);
            other.qualified_name == symbol.qualified_name
                && self.graph.file(at.file).dir == dir
                && (sees_tests || !other.flags.is_test())
                && self.holder(at) == holder
        }
    }

    /// The declarations `bound` stands for in its package, itself among them.
    fn declarations_of(&self, file: u32, bound: SymbolAt) -> impl Iterator<Item = SymbolAt> {
        let named = self.named(self.graph.sym(bound).name);
        let dir = self.graph.file(bound.file).dir;
        self.graph
            .in_package(named, dir)
            .filter(self.alike(file, bound))
    }

    /// Of the declarations `bound` stands for, the own one of `file`, the file of the site, else `bound` unless a build
    /// never compiles it with `file`, else the first such a build does. A name no such build declares binds nothing.
    pub(crate) fn built_with(&self, file: u32, (bound, confidence): Bound) -> Option<Bound> {
        let Twins::Package(built_apart) = self.conventions.twins else {
            return Some((bound, confidence));
        };
        if bound.file == file || !Self::stands_for_a_package((bound, confidence)) {
            return Some((bound, confidence));
        }
        let named = self.named(self.graph.sym(bound).name);
        let own = (self.graph.in_file(named, file).iter().copied()).find(self.alike(file, bound));
        let apart = |other: u32| self.apart(built_apart, file, other);
        let built = || {
            if apart(bound.file) {
                self.declarations_of(file, bound).find(|at| !apart(at.file))
            } else {
                Some(bound)
            }
        };
        own.or_else(built).map(|at| (at, confidence))
    }

    /// The definitions beside `bound` where the tier that bound it, the caller's file or the type its receiver names,
    /// holds them equal: those of its qualified name, kind and holder in its file, and, where the caller's file reaches
    /// `bound` through a file it includes, in every file it includes. A member and its twins are exported, and in
    /// `bound`'s own file only those of a type the file defines more than once. None where the call is made inside
    /// `bound` or one of them, which a build compiles alone.
    fn twins_in_reach(&self, call: &Call, (bound, confidence): Bound) -> Vec<SymbolAt> {
        if !matches!(confidence, confidence::SAME_FILE | confidence::RECEIVER) {
            return Vec::new();
        }
        let symbol = self.graph.sym(bound);
        let named = self.named(symbol.name);
        // constraint: a trait impl's members are never exported, and one type's impls of several traits, or of one
        // trait for several arguments, each define a member of one name
        if named.len() < 2 || (symbol.owner.is_some() && !symbol.exported()) {
            return Vec::new();
        }
        let holder = self.holder(bound);
        let is_twin = |&at: &SymbolAt| {
            let other = self.graph.sym(at);
            at != bound
                && other.qualified_name == symbol.qualified_name
                && other.kind == symbol.kind
                && (other.owner.is_none() || other.exported())
                && self.holder(at) == holder
        };
        let includes = (bound.file != call.file)
            .then(|| self.includes(call.file))
            .filter(|includes| includes.contains(&bound.file));
        let files = std::iter::once(bound.file).chain(
            (includes
                .iter()
                .flat_map(|includes| includes.iter().copied()))
            .filter(|&file| file != bound.file),
        );
        let mut twins: Vec<SymbolAt> = files
            .flat_map(|file| self.graph.in_file(named, file).iter().copied())
            .filter(is_twin)
            .collect();
        if symbol.owner.is_some()
            && twins.iter().any(|twin| twin.file == bound.file)
            && !self.owner_is_defined_twice(symbol, bound.file)
        {
            twins.retain(|twin| twin.file != bound.file);
        }
        let caller = call.caller_at();
        let body = self.holder(caller).unwrap_or(caller);
        if body == bound || twins.contains(&body) {
            twins.clear();
        }
        twins
    }

    // constraint: one type's members of one name in one file are those of impls that differ in its arguments or in the
    // trait they implement, `impl Ptr<str>` beside `impl<T> Ptr<[T]>`, which no build picks between
    /// Whether the file at `file` defines the type that owns the member `symbol` more than once.
    fn owner_is_defined_twice(&self, symbol: &StoredSymbol, file: u32) -> bool {
        let strings = &self.graph.strings;
        let Some(separator) = self.conventions.owner_chain_separator else {
            return false;
        };
        let Some((owner, _)) = strings
            .resolve(symbol.qualified_name)
            .rsplit_once(separator)
        else {
            return false;
        };
        let bare = owner.rsplit_once(separator).map_or(owner, |(_, bare)| bare);
        let Some(bare) = strings.get(bare) else {
            return false;
        };
        (self.graph.in_file(self.named(bare), file).iter())
            .filter(|&&at| {
                let ty = self.graph.sym(at);
                ty.kind.is_type() && strings.resolve(ty.qualified_name) == owner
            })
            .nth(1)
            .is_some()
    }

    fn names_a_made_definition(&self, name: Str) -> bool {
        derived(&self.made_names, name, || {
            self.named(name)
                .iter()
                .any(|&at| self.graph.sym(at).flags.is_made())
        })
    }

    // constraint: a receiver that names a constant holds the class or the module of that name, or a value where the
    // graph holds only a value of it, so a member of a class that one does not derive from is no method it has, and a
    // class the graph does not hold is the runtime's or a library's outside the graph; a value that records its type
    // stands only for the spelling that names it, as `IRB::TOPLEVEL_BINDING` is no `TOPLEVEL_BINDING`. The caller's own
    // class written from the root answers none of its instance methods, and a method of any module where the class
    // can gain it at run time, as a module's `included` hook extends it
    /// Whether the call reaches `at`: where the receiver names a constant, `at` is a member of the class or the module
    /// the receiver names or of one it derives from, or the graph holds only values of the name; any other receiver
    /// reaches every definition. No call on a class outside the class's body reaches an instance method of a name the
    /// runtime gives every class.
    fn constant_receiver_reaches(&self, call: &Call, at: SymbolAt) -> bool {
        let (BareReceivers::Constants, Some(separator), Some(receiver)) = (
            self.conventions.bare_receivers,
            self.conventions.owner_chain_separator,
            call.receiver,
        ) else {
            return true;
        };
        let caller = self.graph.sym(call.caller_at());
        if caller.qualified_name == receiver {
            return true;
        }
        if caller.owner == Some(receiver) {
            return !self.class_object_answers(call, at);
        }
        let strings = &self.graph.strings;
        let written = strings.resolve(receiver);
        if !ends_in_a_constant(written, separator) {
            return !self.class_object_answers(call, at);
        }
        let on_own_class = self.is_on_the_caller_s_class(call);
        if on_own_class && self.is_instance_member(at) {
            return false;
        }
        let (written, from) = written.strip_prefix(separator).map_or_else(
            || (written, strings.resolve(caller.qualified_name)),
            |rooted| (rooted, ""),
        );
        let spells =
            |qualified: Str| spelled_from(from, (written, separator), strings.resolve(qualified));
        let owner = self.graph.sym(at).owner;
        if owner.is_some_and(spells) {
            return !self.class_object_answers(call, at);
        }
        let symbols = std::iter::successors(Some(written), |tail| {
            tail.split_once(separator).map(|(_, tail)| tail)
        })
        .filter_map(|tail| strings.get(tail))
        .flat_map(|tail| self.named(tail).iter().copied());
        let mut classes = (symbols.clone())
            .map(|at| self.graph.sym(at))
            .filter(|symbol| {
                (derives(symbol.kind) || symbol.kind == SymbolKind::Namespace)
                    && spells(symbol.qualified_name)
            })
            .peekable();
        if classes.peek().is_none() {
            return symbols.clone().any(|at| {
                let symbol = self.graph.sym(at);
                is_value(symbol.kind)
                    && (self.graph.file(at.file).value_types(at.index).is_none()
                        || spells(symbol.qualified_name))
            });
        }
        (on_own_class && !self.is_of_the_kind(true, at))
            || owner.is_some_and(|owner| {
                classes.any(|class| self.owner_derives_from(class.qualified_name, owner))
                    && !self.class_object_answers(call, at)
            })
    }

    // constraint: a call on a class looks the name up in the class's own methods, in those of each class above it, and
    // then in the instance methods of `Class`, `Module` and `Object` (`search_method0`, `vm_method.c`:1322, Ruby
    // 3.4.12), before `method_missing` can hand it to an instance
    /// Whether `call`, on a class, runs a method the runtime gives every class where `at` is an instance method.
    fn class_object_answers(&self, call: &Call, at: SymbolAt) -> bool {
        call.on_a_class
            && (self.conventions.class_object_methods)
                .binary_search(&self.graph.strings.resolve(call.callee))
                .is_ok()
            && self.is_instance_member(at)
    }

    /// Whether `call`'s receiver is the class that owns the caller, written from the root, as an extraction records a
    /// class it read from the caller and not from a spelling.
    pub(crate) fn is_on_the_caller_s_class(&self, call: &Call) -> bool {
        let owner = self.graph.sym(call.caller_at()).owner;
        call.on_a_class
            && (call.receiver)
                .and_then(|receiver| self.rooted_constant(receiver))
                .zip(owner)
                .is_some_and(|(rooted, owner)| rooted == self.graph.strings.resolve(owner))
    }

    /// Whether `call`'s receiver is the class of the caller, as an extraction records `self` in a class's own method
    /// and the class of `self` in an instance method: a class below that one runs the caller too, with itself for the
    /// one the receiver names. The same class written by its name records the same receiver.
    pub(crate) fn is_on_the_class_of_self(&self, call: &Call) -> bool {
        self.conventions.class_member_separator.is_some()
            && self.graph.sym(call.caller_at()).owner == call.receiver
            || self.is_on_the_caller_s_class(call)
    }

    /// Whether `at` is a member of a class that its instances answer, and no class's own method.
    fn is_instance_member(&self, at: SymbolAt) -> bool {
        !self.is_of_the_kind(true, at)
            && self.graph.sym(at).owner.is_some_and(|owner| {
                self.qualified_as(owner)
                    .any(|ty| derives(self.graph.sym(ty).kind))
            })
    }

    // constraint: a class of the spelling answers ahead of a value, as a write can stand in a branch that runs only
    // where the class is missing: `Gem::URI = Bundler::URI` in a `rescue LoadError` beside a `module Gem::URI`
    /// What the constant that `call`'s receiver names holds.
    fn constant_value(&self, call: &Call) -> ConstantValue<'_> {
        let (BareReceivers::Constants, Some(separator), Some(receiver)) = (
            self.conventions.bare_receivers,
            self.conventions.owner_chain_separator,
            call.receiver,
        ) else {
            return ConstantValue::NoValueType;
        };
        let strings = &self.graph.strings;
        let spelled = strings.resolve(receiver);
        if !ends_in_a_constant(spelled, separator) {
            return ConstantValue::NoValueType;
        }
        let (written, from) = spelled.strip_prefix(separator).map_or_else(
            || {
                let caller = self.graph.sym(call.caller_at());
                (spelled, strings.resolve(caller.qualified_name))
            },
            |rooted| (rooted, ""),
        );
        let spelled = std::iter::successors(Some(written), |tail| {
            tail.split_once(separator).map(|(_, tail)| tail)
        })
        .filter_map(|tail| strings.get(tail))
        .flat_map(|tail| self.named(tail).iter().copied())
        .filter(|&at| {
            spelled_from(
                from,
                (written, separator),
                strings.resolve(self.graph.sym(at).qualified_name),
            )
        });
        if spelled.clone().any(|at| {
            let kind = self.graph.sym(at).kind;
            derives(kind) || kind == SymbolKind::Namespace
        }) {
            return ConstantValue::NoValueType;
        }
        let mut held = spelled
            .filter(|&at| is_value(self.graph.sym(at).kind))
            .map(|at| self.graph.file(at.file).value_types(at.index));
        let Some(first) = held.next() else {
            return ConstantValue::NoValueType;
        };
        if !held.all(|types| types == first) {
            return ConstantValue::Untold;
        }
        let Some(class) = first.map(|types| strings.resolve(types)) else {
            return ConstantValue::NoValueType;
        };
        if class.is_empty() {
            return ConstantValue::Untold;
        }
        self.graph
            .class_named(class)
            .map_or(ConstantValue::Holds(class, false), |class| {
                ConstantValue::Holds(class, true)
            })
    }

    /// Where capitalised receivers name constants, the owner that a receiver written from the root spells, `Shape` for
    /// `::Shape`; `None` for any other receiver.
    pub(crate) fn rooted_constant(&self, receiver: Str) -> Option<&str> {
        let separator = self.conventions.owner_chain_separator?;
        if self.conventions.bare_receivers != BareReceivers::Constants {
            return None;
        }
        self.graph.strings.resolve(receiver).strip_prefix(separator)
    }

    fn resolve_by_tiers(&self, call: &Call) -> Result<Bound, Miss> {
        let caller = call.caller_at();

        if let Some(at) = call.local {
            let tier = if call.receiver.is_none() && at.file == call.file {
                confidence::SAME_FILE
            } else {
                call.receiver_tier
            };
            return self
                .is_call_target(self.graph.sym(at))
                .then_some((at, tier))
                .ok_or(Miss::NotAdmitted);
        }

        if let Some(bound) = call.on_an_instance {
            return bound;
        }
        if call.receiver_type == ReceiverType::Several {
            return Err(Miss::Ambiguous);
        }
        if let Some(bound) = self.through_binding(call) {
            return bound;
        }
        if self.reads_type_paths()
            && let Some(receiver) = call.receiver
            && !self.graph.strings.resolve(receiver).is_empty()
        {
            // constraint: a call through an embedded field calls the field's value, and the type that answers for the
            // field is no callee
            let binds = |symbol: &StoredSymbol| {
                !symbol.kind.is_type()
                    && self.is_call_target(symbol)
                    && self.is_of_the_call_s_form(call, symbol.kind)
                    && Self::takes_the_arguments(call, symbol)
            };
            return match self.typed_member((caller, receiver), call.callee, binds) {
                Typed::Member(at) => Ok((at, confidence::RECEIVER)),
                Typed::Imported => Err(Miss::ExternalImport),
                Typed::Undeclared => Err(Miss::Undefined),
                Typed::NoMethod => Err(Miss::NotAdmitted),
                Typed::PastBound => Err(Miss::PastBound),
                Typed::Unknown => self.resolve_by_name(&Call {
                    receiver: Some(Str::EMPTY),
                    ..*call
                }),
            };
        }

        if let Some(at) = self.written_inside_an_enclosing_scope(call) {
            return self.written_specialization(call, (at, confidence::QUALIFIED_TAIL));
        }
        if self
            .graph
            .strings
            .resolve(call.callee)
            .contains(QUALIFIER_SEPARATORS)
            && let Some(at) = self.qualified(call.callee)
        {
            let symbol = self.graph.sym(at);
            if self.is_candidate(call, at) && symbol.qualified_name != symbol.name {
                let (bound, confidence) =
                    self.written_specialization(call, (at, confidence::QUALIFIED))?;
                return (self.can_mean(call, bound))
                    .then_some((bound, confidence))
                    .ok_or(Miss::Undefined);
            }
        }
        if let Some((scope, tail)) = self.trailing_pair(call.callee)
            && let Some(at) = self.qualified(tail)
            && self.is_candidate(call, at)
        {
            let bound = self.member_of_the_written_class(
                call,
                (scope, tail),
                (at, confidence::QUALIFIED_TAIL),
            )?;
            return self.as_the_library_s(call, bound);
        }
        if let Some(at) = self.nested_in_written_owner(call) {
            return self.as_the_library_s(call, (at, confidence::QUALIFIED_TAIL));
        }
        if let Some(bound) = self.member_of_the_caller_s_base(call) {
            return bound;
        }

        self.bare_specialization(call, self.resolve_by_export_or_name(call)?)
    }

    // constraint: a module namespace's members are the names its module exports, so a free definition answers ahead of
    // a function a body declares; that function answers where none does, and only from the caller's file or a file its
    // imports reach, since a module can export a value that holds it under a pattern no symbol stands for,
    // `export const { get } = made()`
    fn resolve_by_export_or_name(&self, call: &Call) -> Result<Bound, Miss> {
        let bound = self.resolve_by_name(call);
        let on_a_module_namespace = matches!(
            self.conventions.local_functions,
            LocalFunctions::CarriedByValues
        ) && call.receiver.is_some()
            && !call.calls_a_value;
        if !on_a_module_namespace || bound.is_ok_and(|(at, _)| self.graph.sym(at).owner.is_none()) {
            return bound;
        }
        let carried = self.resolve_by_name(&Call {
            calls_a_value: true,
            ..*call
        });
        if carried.is_ok_and(|(_, tier)| tier < confidence::RE_EXPORT) {
            bound
        } else {
            carried
        }
    }

    // constraint: a receiver that spells a chain of calls, `T::m()::n()?`, or one from a field, `T::.f::n()`, names the
    // owner its last step gives; one that reaches no type takes the value after its `|`, which the graph interned
    // with it, else the empty receiver
    fn with_returned_receiver(&self, call: Call) -> Call {
        let strings = &self.graph.strings;
        if let Receivers::ReturnedInstances(maker) = self.conventions.receivers {
            return self.with_an_instance(call, maker);
        }
        let reads_fields = self.conventions.receivers == Receivers::InheritedFields;
        let reads_bodies = self.reads_pasted_bodies();
        if self.conventions.receivers != Receivers::ReturnPaths && !reads_fields && !reads_bodies {
            return call;
        }
        let spelled = call
            .receiver
            .map_or("", |receiver| strings.resolve(receiver));
        if reads_bodies {
            let Some(bodies) = spelled.strip_prefix('+') else {
                return call;
            };
            return Call {
                receiver: None,
                local: self.member_of_a_pasted_body(&call, bodies),
                ..call
            };
        }
        if reads_fields {
            return if spelled.contains("()") {
                self.on_a_returned_class(call, spelled)
            } else {
                self.with_a_declared_type(call, spelled)
            };
        }
        if let Some(union) = call.receiver.filter(|_| spelled.starts_with('|')) {
            return self.on_a_union(call, union);
        }
        let (path, value) = spelled.split_once('|').unwrap_or((spelled, ""));
        let (owner, start) = if let Some((owner, field)) = path.split_once("::.") {
            (self.field_path_owner(&call, owner, field), "")
        } else if let Some((head, rest)) = path.split_once("()") {
            let called = head.rsplit_once("::").unwrap_or(("", head));
            (self.owner_of_a_path(&call, called, rest), called.0)
        } else {
            return if self.marks_a_value_from_outside(spelled) {
                Call {
                    receiver_type: ReceiverType::ValueFromOutside,
                    ..call
                }
            } else {
                self.on_a_named_class(call)
            };
        };
        if let Some((union, site, tier)) = owner
            && self.reads_types_through_imports()
        {
            let on_the_result = Call {
                receiver: Some(union),
                receiver_site: site,
                receiver_tier: tier,
                ..call
            };
            return self.on_a_union(on_the_result, union);
        }
        let receiver_type = match owner {
            Some((owner, ..)) if self.holds_no_type(owner) => ReceiverType::Outside,
            None if path == spelled && self.starts_outside_the_graph(call.file, start) => {
                ReceiverType::ValueFromOutside
            }
            _ => ReceiverType::Unread,
        };
        Call {
            receiver: owner.map_or_else(|| strings.get(value), |(owner, ..)| Some(owner)),
            receiver_site: owner.map_or(call.receiver_site, |(_, site, _)| site),
            receiver_type,
            ..call
        }
    }

    /// `call`, where it is on a name that may be a class's, on the class or the namespace its file means by that name.
    fn on_a_named_class(&self, call: Call) -> Call {
        // constraint: a minifier's names say nothing of a type
        if !call.on_a_class
            || !self.reads_types_through_imports()
            || self.graph.flags(call.caller_at()).is_generated()
        {
            return call;
        }
        let Some(class) = call.receiver else {
            return call;
        };
        let on_the_class = self.on_a_union(call, class);
        if on_the_class.receiver_type == ReceiverType::Outside {
            let (_, namespace) = self.first_name(self.graph.strings.resolve(class));
            if !namespace.is_empty() {
                let exported = self.target_through_an_import(&call, class);
                return Call {
                    receiver: Some(Str::EMPTY),
                    receiver_tier: confidence::IMPORT,
                    local: exported.map(|(at, _)| at),
                    ..call
                };
            }
            if self.is_on_a_global_from_outside(&call, class) {
                return on_the_class;
            }
            return Call {
                receiver_type: ReceiverType::NoClass,
                ..call
            };
        }
        on_the_class
    }

    // constraint: a class expression that is an argument is no symbol, and its name is the owner of its members alone
    /// Whether `name`, which `call` is made on, is written as a class's, and neither its file nor an import of it
    /// declares it, nor does the graph hold a type of it or a member that it owns by the call's name.
    fn is_on_a_global_from_outside(&self, call: &Call, name: Str) -> bool {
        (self.graph.strings.resolve(name)).starts_with(|first: char| first.is_uppercase())
            && self.holds_no_type(name)
            && self.graph.in_file(self.named(name), call.file).is_empty()
            && self.led_by_an_import(call.file, (name, "")).is_none()
            && (self.named(call.callee).iter()).all(|&at| self.owner(at) != Some(name))
    }

    // constraint: a Rust path reads its types through `of_the_receiver_s_type`
    pub(crate) fn reads_types_through_imports(&self) -> bool {
        self.conventions.receivers == Receivers::ReturnPaths
            && self.conventions.value_uses == ValueUses::Imported
    }

    /// `call` on the type its receiver, written `spelled`, names under [`Receivers::InheritedFields`]: the one the
    /// field it names is declared as, past the type aliases.
    fn with_a_declared_type(&self, call: Call, spelled: &str) -> Call {
        let hidden = (self.package_named(&call))
            .filter(|name| !name.contains('.') && self.reads_a_property(&call, name));
        let written = (spelled.strip_prefix("->").or(hidden)).map_or(call.receiver, |field| {
            self.class_of_an_inherited_field(&call, field)
                .or(Some(Str::EMPTY))
        });
        let receiver = written.map(|written| self.unaliased(call.file, written));
        Call {
            receiver,
            type_arguments: (call.type_arguments).filter(|_| receiver == written),
            arguments: call.arguments.saturating_add(u8::from(hidden.is_some())),
            ..call
        }
    }

    /// `call` on the class that the path of calls `spelled` gives under [`Receivers::InheritedFields`], else on the
    /// value after the path's `|`.
    fn on_a_returned_class(&self, call: Call, spelled: &str) -> Call {
        let strings = &self.graph.strings;
        let (path, value) = spelled.split_once('|').unwrap_or((spelled, ""));
        let class = path.split_once("()").and_then(|(head, rest)| {
            let (owner, method) = head.rsplit_once("::").unwrap_or(("", head));
            let owner = match owner.strip_prefix("->") {
                Some(field) => strings.resolve(self.class_of_an_inherited_field(&call, field)?),
                None => owner,
            };
            // constraint: a start that the graph guesses among several functions of its full name tells no type
            self.returned_owner(&call, ((owner, method), call.caller_at()), rest)
                .filter(|&(_, _, tier)| Certainty::of(tier) != Certainty::Guess)
        });
        Call {
            receiver: class.map_or_else(|| strings.get(value), |(class, ..)| Some(class)),
            ..call
        }
    }

    // constraint: a receiver that starts with `..` is a value whose type its file shows to lie outside the tree
    fn marks_a_value_from_outside(&self, spelled: &str) -> bool {
        self.conventions.member_calls == MemberCalls::ModulePaths && spelled.starts_with("..")
    }

    // constraint: a chain of calls from a type whose last name no type in the file's reach bears runs methods the graph
    // does not hold, each of which gives a value from outside too, unless the type takes the tree's types as arguments
    // and may hand one back, which the `|` at the chain's end marks; `start` is empty where no type starts the chain
    fn starts_outside_the_graph(&self, file: u32, start: &str) -> bool {
        self.conventions.member_calls == MemberCalls::ModulePaths
            && !start.is_empty()
            && self.types_the_package_reaches(file, start).next().is_none()
    }

    fn with_an_instance(&self, call: Call, maker: &str) -> Call {
        let strings = &self.graph.strings;
        let Some(receiver) = call.receiver else {
            return call;
        };
        let Some((made_by, name)) = strings.resolve(receiver).split_once("()|") else {
            return self.on_an_imported_class(call, receiver);
        };
        let called = self.class_called(&call, made_by);
        let bound = called.and_then(|((class, tier), is_reached)| {
            let bound = match self.member_of_an_instance(&call, class) {
                Some(at) if is_reached => Ok((at, tier.min(self.member_tier(class, at)))),
                Some(_) => Err(Miss::NotExported),
                None if tier < confidence::UNIQUE
                    || self.may_hold_other_members(&call, class, maker) =>
                {
                    return None;
                }
                None => Err(self.unadmitted(&call)),
            };
            Some((self.graph.sym(class).name, bound))
        });
        Call {
            receiver: bound.map_or_else(|| strings.get(name), |(class, _)| Some(class)),
            on_an_instance: bound.map(|(_, bound)| bound),
            ..call
        }
    }

    // constraint: a from-import binds a name to the attribute its module has under it, and to a submodule only where it
    // has none (`_PyEval_ImportFrom`, `Python/ceval.c:3167-3196` of cpython), so a class that a package takes the name
    // for answers ahead of the module, and no class of the same name elsewhere does
    /// `call`, where an import binds the name `receiver` it is made on to a class, on that class.
    fn on_an_imported_class(&self, call: Call, receiver: Str) -> Call {
        let Some(Ok((class, confidence))) =
            self.reached_through_imports(call.caller_at(), receiver)
        else {
            return call;
        };
        if self.graph.sym(class).kind != SymbolKind::Class {
            return call;
        }
        let Some(at) = self.member_of_a_type(&call, &[class], &self.candidates(&call)) else {
            return Call {
                receiver_type: ReceiverType::NoClass,
                ..call
            };
        };
        let bound = if self.graph.sym(at).kind == SymbolKind::Field {
            Err(Miss::NotAdmitted)
        } else {
            Ok((
                at,
                member_tier_of(confidence).min(self.member_tier(class, at)),
            ))
        };
        Call {
            on_an_instance: Some(bound),
            ..call
        }
    }

    // constraint: a class of the name that nearness alone picks may be another than the one the call constructs, so it
    // tells neither what the instance holds nor what it lacks; one the arms of an import leave open tells, as a guess,
    // what the instance holds
    /// The class that calling `written` where `call` is made constructs, with the confidence of that call, and whether
    /// the call reaches it: one on a module that does not hold the class its name binds makes an object of another.
    fn class_called(&self, call: &Call, written: &str) -> Option<(Bound, bool)> {
        let strings = &self.graph.strings;
        if let Some(local) = written.strip_prefix('{') {
            let index: u32 = local.strip_suffix('}')?.parse().ok()?;
            let symbol = self.graph.file(call.file).symbols.get(index as usize)?;
            return (symbol.kind == SymbolKind::Class).then_some((
                (SymbolAt::new(call.file, index), confidence::RECEIVER),
                true,
            ));
        }
        let (receiver, name) = match written.rsplit_once('.') {
            Some((receiver, name)) => (Some(strings.get(receiver)?), name),
            None => (None, written),
        };
        let construction = Call {
            receiver,
            in_closure: call.in_closure,
            line: call.line,
            ..Call::bare(call.caller_at(), strings.get(name)?)
        };
        let ((class, confidence), is_reached) = match self.resolve_call(&construction) {
            Ok(bound) => (bound?, true),
            Err(Miss::NotExported) => (self.resolve_by_name(&construction).ok()?, false),
            Err(_) => return None,
        };
        let is_told = confidence >= confidence::UNIQUE
            || (is_reached && confidence == confidence::FIRST_PARTY);
        (self.graph.sym(class).kind == SymbolKind::Class && is_told)
            .then_some(((class, member_tier_of(confidence)), is_reached))
    }

    // constraint: a call on a union the caller narrows runs the member of one of its types, so the one type that
    // declares the name is the receiver, and several leave the call ambiguous; a union none of whose types the graph
    // holds calls into code outside the graph
    fn on_a_union(&self, call: Call, union: Str) -> Call {
        let strings = &self.graph.strings;
        let mut undeclaring = None;
        let mut declaring: Option<(Str, Bound)> = None;
        for (name, member) in self.members_on(call, union) {
            match member {
                Some((at, _)) if declaring.is_some_and(|(_, (declared, _))| declared != at) => {
                    return Call {
                        receiver_type: ReceiverType::Several,
                        ..call
                    };
                }
                Some(member) => declaring = Some((name, member)),
                None => undeclaring = undeclaring.filter(|_| name != Str::EMPTY).or(Some(name)),
            }
        }
        let bound = declaring.map(|(_, member)| member);
        let (receiver, receiver_type) = if let Some((name, _)) = declaring {
            (Some(name), ReceiverType::Unread)
        } else if types_of(strings.resolve(union)).any(|name| name == "?") {
            (Some(Str::EMPTY), ReceiverType::Unread)
        } else if undeclaring.is_some() {
            (undeclaring, ReceiverType::Undeclaring(union))
        } else {
            let mut names = types_of(strings.resolve(union));
            // constraint: the one name an import of code outside the graph binds is why the call binds nothing, and a
            // qualified name, `ns.Remote`, is bound by its first segment
            let separator = self.conventions.owner_chain_separator;
            let imported = (names.next().filter(|_| names.next().is_none()))
                .and_then(|name| separator.map_or(Some(name), |at| name.split(at).next()))
                .and_then(|name| strings.get(name))
                .filter(|&name| self.binding(call.receiver_site.file, name) == Some(None));
            (imported.or(call.receiver), ReceiverType::Outside)
        };
        Call {
            receiver,
            receiver_type,
            receiver_tier: bound
                .map_or(call.receiver_tier, |(_, tier)| tier.min(call.receiver_tier)),
            local: bound.map(|(at, _)| at),
            ..call
        }
    }

    /// The types of `union` the graph can hold, as [`held_types`](Self::held_types) names them, each with the member of
    /// the call's name it has and the confidence at which a call on it binds that member.
    fn members_on(
        &self,
        call: Call,
        union: Str,
    ) -> impl Iterator<Item = (Str, Option<Bound>)> + '_ {
        self.held_types(call.receiver_site, union, call.receiver_meaning())
            .into_iter()
            .map(move |held| {
                let on_the_type = Call {
                    receiver: Some(held.name),
                    ..call
                };
                let member = self.member_of_a_type(
                    &on_the_type,
                    &held.types,
                    &self.candidates(&on_the_type),
                );
                (held.name, member.map(|at| (at, held.tier)))
            })
    }

    // constraint: a type alias is the type it names and no new one (`src/compiler/checker.ts:13500`,
    // getDeclaredTypeOfTypeAlias), and what it names beside the types of the graph is not recorded
    /// The types that `union` names where `site` spells it, of the kinds `meaning` admits, those outside the graph
    /// left out; past an alias, the types it names in its own file. Past an alias of `any` follows the empty name, that
    /// of a value of no known type, with no type.
    pub(crate) fn held_types(&self, site: SymbolAt, union: Str, meaning: Meaning) -> Vec<HeldType> {
        let strings = &self.graph.strings;
        let mut held: Vec<HeldType> = types_of(strings.resolve(union))
            .filter_map(|written| self.type_in_the_graph(site, written, meaning))
            .collect();
        let mut next = 0;
        while let Some(HeldType { types, tier, .. }) = held.get(next) {
            next += 1;
            let tier = *tier;
            let Some(&alias) = types.first() else {
                continue;
            };
            if self.graph.sym(alias).kind != SymbolKind::TypeAlias {
                continue;
            }
            let Some(named) = self.graph.file(alias.file).value_types(alias.index) else {
                continue;
            };
            let named = strings.resolve(named);
            if named == "| ?" {
                held.push(HeldType {
                    name: Str::EMPTY,
                    types: Vec::new(),
                    tier,
                });
                continue;
            }
            let meant: Vec<HeldType> = types_of(named)
                .filter_map(|written| self.type_in_the_graph(alias, written, meaning))
                .filter(|meant| held.iter().all(|other| other.types != meant.types))
                .map(|meant| HeldType {
                    tier: meant.tier.min(tier),
                    ..meant
                })
                .collect();
            held.extend(meant);
        }
        held
    }

    // constraint: TypeScript reads a type's name in the scopes around it, then among the names the file declares and
    // imports, passing over one that names no type, then among the globals
    // (`src/compiler/utilities.ts:11511`, resolveNameHelper), which the graph does not tell from a namesake, as likely
    // as the type meant
    /// The types that `written` names where `site` spells it; `None` where they lie outside the graph.
    fn type_in_the_graph(
        &self,
        site: SymbolAt,
        written: &str,
        meaning: Meaning,
    ) -> Option<HeldType> {
        let last = (self.conventions.owner_chain_separator)
            .and_then(|separator| written.rsplit(separator).next())
            .unwrap_or(written);
        let own: Vec<SymbolAt> = self
            .owners_written(last, Some(site.file), meaning)
            .collect();
        let scope_of = |at: SymbolAt| self.shared_scope(site, at, written);
        let innermost = own
            .iter()
            .filter_map(|&at| scope_of(at))
            .max_by_key(|scope| scope.index);
        if innermost.is_some() {
            let declared = own.into_iter().filter(|&at| scope_of(at) == innermost);
            return self.held(declared.collect(), confidence::RECEIVER);
        }
        let (head, rest) = self.first_name(written);
        if let Some(head) = self.graph.strings.get(head)
            && let Some(led) = self.led_by_an_import(site.file, (head, rest))
        {
            let Led::To(path) = led else {
                let imported = self.named_import(site.file, head)?.source;
                let imported = self.graph.strings.resolve(imported);
                return self.type_of_an_ambient_module((imported, rest), meaning);
            };
            let found = self.type_of_a_module(path, meaning);
            if found.is_some() || meaning == Meaning::Value {
                return found;
            }
        }
        let declared = own
            .into_iter()
            .filter(|&at| self.is_at_top_level(at, written));
        self.held(declared.collect(), confidence::RECEIVER)
            .or_else(|| {
                let namesakes = (self.owners_written(written, None, meaning))
                    .filter(|&at| !self.is_private_to_its_file(at));
                self.held(namesakes.collect(), confidence::UNIQUE)
            })
    }

    fn held(&self, types: Vec<SymbolAt>, tier: u8) -> Option<HeldType> {
        let name = self.graph.sym(*types.first()?).name;
        Some(HeldType { name, types, tier })
    }

    /// The first name of `written` and what follows its separator, empty where nothing does.
    fn first_name<'w>(&self, written: &'w str) -> (&'w str, &'w str) {
        (self.conventions.owner_chain_separator)
            .and_then(|separator| written.split_once(separator))
            .unwrap_or((written, ""))
    }

    // constraint: an import specifier names an export of the module it imports, and an `import * as` the module itself
    // (ECMA-262 ImportEntries, `spec.html:29769-29803`)
    /// Where an import of `file` leads the name `head` and the names `rest` after it, `None` where none binds `head`.
    fn led_by_an_import<'w>(&self, file: u32, (head, rest): (Str, &'w str)) -> Option<Led<'w>> {
        let strings = &self.graph.strings;
        if let Some(&(_, module)) =
            (self.bindings(file).defaults.iter()).find(|&&(held, _)| held == head)
        {
            let default = strings.get(ImportBinding::DEFAULT_EXPORT);
            return Some(default.map_or(Led::OutsideTheGraph, |default| {
                Led::To((module, default, rest))
            }));
        }
        let import = self.named_import(file, head)?;
        let module = import.target.and_then(|target| self.graph.slot_of(target));
        let path = module.and_then(|module| {
            if import.is_aliased {
                return Some((module, import.source, rest));
            }
            let (name, rest) = self.first_name(rest);
            let name = strings.get(name).filter(|&name| name != Str::EMPTY)?;
            Some((module, name, rest))
        });
        Some(path.map_or(Led::OutsideTheGraph, Led::To))
    }

    /// The types that the file the path starts at exports by it: its own, or those its re-exports lead to.
    fn type_of_a_module(&self, path: Exported<'_>, meaning: Meaning) -> Option<HeldType> {
        self.exported(path, &mut HashSet::default(), &|(module, head, rest)| {
            let mut written = self.graph.strings.resolve(head).to_owned();
            let mut named = self.graph.in_file(self.named(head), module).iter().copied();
            if !named
                .any(|at| self.is_at_top_level(at, &written) && !self.is_private_to_its_file(at))
            {
                return None;
            }
            if !rest.is_empty() {
                written.push_str(self.conventions.owner_chain_separator?);
                written.push_str(rest);
            }
            let types = (self.owners_written(&written, Some(module), meaning))
                .filter(|&at| self.is_at_top_level(at, &written));
            self.held(types.collect(), confidence::RECEIVER)
        })
    }

    /// The free definition that `call` names on `receiver`, a name that an import binds or the path of a namespace
    /// behind one.
    fn target_through_an_import(&self, call: &Call, receiver: Str) -> Option<Bound> {
        let strings = &self.graph.strings;
        let mut rest = Cow::Borrowed(strings.resolve(call.callee));
        let (head, namespace) = self.first_name(strings.resolve(receiver));
        if !namespace.is_empty() {
            let separator = self.conventions.owner_chain_separator?;
            rest = Cow::Owned(format!("{namespace}{separator}{rest}"));
        }
        let Led::To(path) = self.led_by_an_import(call.file, (strings.get(head)?, &rest))? else {
            return None;
        };
        self.target_of_a_module(call, path)
    }

    /// The free definition that `call` names by the path.
    fn target_of_a_module(&self, call: &Call, path: Exported<'_>) -> Option<Bound> {
        self.exported(path, &mut HashSet::default(), &|(module, name, rest)| {
            let defined = self.graph.in_file(self.named(name), module).iter().copied();
            let shown = defined.filter(|&at| {
                self.is_a_value_of_its_module(at) && !self.is_private_to_its_file(at)
            });
            self.free_target(call, shown).filter(|_| rest.is_empty())
        })
        .map(|at| (at, confidence::IMPORT))
    }

    // constraint: a module's own exports and the re-exports that name one come ahead of its `export *`, which hands on
    // no `default` (ECMA-262 ResolveExport, `spec.html:29109-29141`)
    /// What `found` gives for the path, or for the first path that the re-exports of its file lead to.
    fn exported<T>(
        &self,
        (module, head, rest): Exported<'_>,
        visited: &mut HashSet<(u32, Str, usize), FixedState>,
        found: &impl Fn(Exported<'_>) -> Option<T>,
    ) -> Option<T> {
        if !visited.insert((module, head, rest.len())) {
            return None;
        }
        if let Some(found) = found((module, head, rest)) {
            return Some(found);
        }
        let re_exports = &self.graph.file(module).re_exports;
        let is_no_star_s = re_exports.iter().any(|it| it.local_name == head)
            || self.graph.strings.resolve(head) == ImportBinding::DEFAULT_EXPORT;
        let mut handed_on = re_exports.iter().filter_map(|re_export| {
            let is_named = re_export.local_name == head;
            let (name, rest) = if is_named && Some(re_export.source_name) == self.star {
                let (name, rest) = self.first_name(rest);
                (self.graph.strings.get(name)?, rest)
            } else if is_named {
                (re_export.source_name, rest)
            } else if !is_no_star_s && Some(re_export.local_name) == self.star {
                (head, rest)
            } else {
                return None;
            };
            Some((self.graph.slot_of(re_export.source_file?)?, name, rest))
        });
        handed_on.find_map(|path| self.exported(path, visited, found))
    }

    // constraint: TypeScript takes the `declare module` of a specifier ahead of any file
    // (`src/compiler/checker.ts:4737`), and only a file that is no module, or a declaration file, declares one
    /// The types that the names `rest` after `imported`, what an import takes of a module outside the graph as its
    /// binding writes it, lead to where a file of the graph declares that module.
    fn type_of_an_ambient_module(
        &self,
        (imported, rest): (&str, &str),
        meaning: Meaning,
    ) -> Option<HeldType> {
        let separator = self.conventions.owner_chain_separator?;
        let (module, export) = imported.rsplit_once('/')?;
        let qualified = match (self.exported_by_an_ambient_module(module, export)?, rest) {
            ("", _) | ("*", "") => return None,
            ("*", name) | (name, "") => format!("{module}{separator}{name}"),
            (namespace, name) => format!("{module}{separator}{namespace}{separator}{name}"),
        };
        let types: Vec<SymbolAt> = (self.owners_written(&qualified, None, meaning))
            .filter(|at| !self.graph.exports_only(at.file))
            .collect();
        (!types.is_empty()).then_some(HeldType {
            name: self.graph.strings.get(&qualified)?,
            types,
            tier: confidence::RECEIVER,
        })
    }

    // constraint: a default import of a declared module with no `default` export is the module itself
    // (`src/compiler/checker.ts:3791`, canHaveSyntheticDefault, TypeScript at 1e4744d68)
    /// The name that `export`, an export of the module that a file of the graph declares by `module`, has inside that
    /// module, `*` for the module itself; `None` where the module takes the export from another one.
    fn exported_by_an_ambient_module<'s>(
        &'s self,
        module: &str,
        export: &'s str,
    ) -> Option<&'s str> {
        let strings = &self.graph.strings;
        let separator = self.conventions.owner_chain_separator?;
        let exported = strings.get(&format!("{module}{separator}{export}"));
        let record = (self.named(strings.get(module)?).iter()).find_map(|at| {
            let file = self.graph.file(at.file);
            let mut re_exports = file.re_exports.iter();
            Some((
                file.path,
                re_exports.find(|it| Some(it.local_name) == exported)?,
            ))
        });
        match record {
            Some((path, re_export)) => (re_export.source_file == Some(path))
                .then(|| strings.resolve(re_export.source_name)),
            None if export == ImportBinding::DEFAULT_EXPORT => Some("*"),
            None => Some(export),
        }
    }

    /// The symbols of the name `written` spells, qualified or not, of the kinds `meaning` admits, those of `file` where
    /// one is given.
    fn owners_written(
        &self,
        written: &str,
        file: Option<u32>,
        meaning: Meaning,
    ) -> impl Iterator<Item = SymbolAt> + '_ {
        let last = (self.conventions.owner_chain_separator)
            .and_then(|separator| written.rsplit(separator).next())
            .unwrap_or(written);
        let strings = &self.graph.strings;
        let qualified = (last.len() < written.len()).then(|| strings.get(written));
        (strings.get(last).into_iter())
            .flat_map(move |last| {
                let named = self.named(last);
                file.map_or(named, |file| self.graph.in_file(named, file))
            })
            .copied()
            .filter(move |&at| {
                let kind = self.graph.sym(at).kind;
                let has_the_meaning = match meaning {
                    Meaning::Type => kind.is_type(),
                    Meaning::Value => matches!(
                        kind,
                        SymbolKind::Class | SymbolKind::Enum | SymbolKind::Namespace
                    ),
                };
                has_the_meaning
                    && qualified
                        .is_none_or(|written| written == Some(self.graph.sym(at).qualified_name))
            })
    }

    // constraint: a declaration in a body or a namespace hides the name an import or a file's top level binds, inside
    // it alone
    /// The body or the namespace around `site` that declares `at`, which `written` names there.
    fn shared_scope(&self, site: SymbolAt, at: SymbolAt, written: &str) -> Option<SymbolAt> {
        let strings = &self.graph.strings;
        let qualified = strings.resolve(self.graph.sym(at).qualified_name);
        let scope = qualified.strip_suffix(written)?;
        let is_around =
            |&scope: &SymbolAt| site.index != FILE_SCOPE.0 && self.encloses(scope, site);
        if scope.is_empty() {
            return self.function_around(at).filter(is_around);
        }
        let namespace = scope.strip_suffix(self.conventions.owner_chain_separator?)?;
        self.qualified_as(strings.get(namespace)?).find(|scope| {
            scope.file == at.file
                && self.graph.sym(*scope).kind == SymbolKind::Namespace
                && is_around(scope)
        })
    }

    /// Whether `at` is what `written` names at the top level of its file.
    fn is_at_top_level(&self, at: SymbolAt, written: &str) -> bool {
        self.graph
            .strings
            .resolve(self.graph.sym(at).qualified_name)
            == written
            && self.function_around(at).is_none()
    }

    // constraint: a call returns the return type of the signature it resolves, and a member of its value is looked up
    // in that type alone, so a path that returns a type the graph holds no definition of calls into code outside the
    // graph; a type the graph holds keeps every tier, since an alias of a class reaches its members only by their name
    fn holds_no_type(&self, owner: Str) -> bool {
        self.types_written(self.graph.strings.resolve(owner))
            .next()
            .is_none()
    }

    fn types_written(&self, written: &str) -> impl Iterator<Item = SymbolAt> {
        let last = (self.conventions.owner_chain_separator)
            .and_then(|separator| written.rsplit(separator).next())
            .unwrap_or(written);
        (self.graph.strings.get(last).into_iter()).flat_map(|last| self.named_types(last))
    }

    pub(crate) fn named_types(&self, name: Str) -> impl Iterator<Item = SymbolAt> {
        (self.named(name).iter().copied()).filter(|&at| self.graph.sym(at).kind.is_type())
    }

    fn types_the_package_reaches(
        &self,
        file: u32,
        written: &str,
    ) -> impl Iterator<Item = SymbolAt> {
        let gate = self.gate(file);
        self.types_written(written)
            .filter(move |&at| gate.is_none_or(|gate| gate.admits_at(self.graph, at)))
    }

    // constraint: a value of a type outside the graph has, of the graph's methods, only those of a trait of the tree,
    // whose member or whose `impl` for the type, or for a type parameter, the call binds. A type the member's file
    // declares under the owner's path is the owner, and an `impl` beside the call names by the receiver's name the type
    // the receiver does; past both, the owner is one of the types of its name in reach, since a file's `use` of a type
    // outside the graph leaves no trace that would tell that type from a namesake
    fn extends_a_type_outside(&self, call: &Call, at: SymbolAt) -> bool {
        let strings = &self.graph.strings;
        let Some(owner) = self.graph.sym(at).owner.map(|owner| strings.resolve(owner)) else {
            return true;
        };
        let mut only_traits = true;
        for ty in self.types_the_package_reaches(at.file, owner) {
            let declared = self.graph.sym(ty);
            let is_trait = declared.kind == SymbolKind::Interface;
            if ty.file == at.file
                && Some(strings.resolve(declared.qualified_name)) == self.qualified_owner(at)
            {
                return is_trait;
            }
            only_traits &= is_trait;
        }
        only_traits
            || (at.file == call.file
                && (call.receiver)
                    .and_then(|receiver| strings.resolve(receiver).strip_prefix(".."))
                    == Some(owner))
    }

    // constraint: a path `T::.f` starts at the field `f` of `T`, found as the owner tier finds a method among the
    // fields of the name the caller's package reaches, whose value type gives the owner the calls after it start from;
    // a field that holds an `Option` or a `Result` reaches no type, since no step of the path unwraps it
    fn field_path_owner(
        &self,
        call: &Call,
        owner: &str,
        steps: &str,
    ) -> Option<(Str, SymbolAt, u8)> {
        let strings = &self.graph.strings;
        let (field, rest) = steps.split_once("::").unwrap_or((steps, ""));
        let callee = strings.get(field)?;
        let named = self.named(callee);
        let gate = self.gate(call.file);
        let fields = (named.iter().copied())
            .filter(|&at| {
                self.graph.sym(at).kind == SymbolKind::Field
                    && gate
                        .as_ref()
                        .is_none_or(|gate| gate.admits_at(self.graph, at))
            })
            .collect();
        let step = Call {
            callee,
            receiver: Some(strings.get(owner)?),
            ..*call
        };
        let candidates = Candidates::scanned(named, fields, false);
        let at = self.member_of_the_receiver_s_owner(&step, &candidates)?;
        let declared = self.graph.file(at.file).value_types(at.index)?;
        if strings.resolve(declared).starts_with('?') {
            return None;
        }
        if rest.is_empty() {
            return Some((declared, at, confidence::RECEIVER));
        }
        let (head, rest) = rest.split_once("()")?;
        self.returned_owner(call, ((strings.resolve(declared), head), at), rest)
    }

    // constraint: each method of the path is found as the owner tier finds a call's, or on the type its owner names in
    // the file that writes it, a path's first call written on no owner as a bare call binds, and its value type gives
    // the next owner, as a type such a call constructs does; a `?` after a call takes what an `Option`, a `Result` or a
    // `Promise` holds, a value type marked `?` spells only that, and the two meet or the path reaches no type
    /// The owner the path gives, the definition that spells it, and the confidence at which a call on it binds: a
    /// function that the name alone finds gives a value as likely as the function.
    fn returned_owner(
        &self,
        call: &Call,
        ((mut owner, mut method), mut site): ((&str, &str), SymbolAt),
        mut rest: &str,
    ) -> Option<(Str, SymbolAt, u8)> {
        let strings = &self.graph.strings;
        let mut tier = confidence::RECEIVER;
        loop {
            let unwrapped = rest.strip_prefix('?');
            rest = unwrapped.unwrap_or(rest);
            let callee = strings.get(method)?;
            let at = if owner.is_empty() {
                let step = Call {
                    callee,
                    receiver: None,
                    calls_a_value: false,
                    arguments: 0,
                    ..*call
                };
                let (at, bound) = self.resolve_by_tiers(&step).ok()?;
                tier = Some(bound)
                    .filter(|&bound| bound <= confidence::UNIQUE)
                    .unwrap_or(tier);
                at
            } else if self.reads_types_through_imports() {
                let step = Call {
                    callee,
                    receiver: strings.get(owner),
                    receiver_site: site,
                    receiver_tier: tier,
                    arguments: 0,
                    ..*call
                };
                let on_the_owner = self.on_the_owner_of_a_path(step)?;
                tier = on_the_owner.1;
                on_the_owner.0
            } else {
                let step = Call {
                    callee,
                    receiver: Some(strings.get(owner)?),
                    receiver_site: site,
                    arguments: 0,
                    ..*call
                };
                let candidates = self.candidates(&step);
                self.member_of_the_receiver_s_owner(&step, &candidates)?
            };
            let symbol = self.graph.sym(at);
            // constraint: a bare call binds a class of its file by the name alone, while the class a `new` constructs
            // is the one of the innermost scope around it
            let names_its_own = owner.is_empty() && symbol.kind.is_type() && at.file == call.file;
            site = if names_its_own { call.caller_at() } else { at };
            let types = if symbol.kind.is_type()
                && (owner.is_empty() || self.reads_types_through_imports())
            {
                symbol.qualified_name
            } else {
                self.graph.file(at.file).value_types(at.index)?
            };
            let returned = strings.resolve(types);
            let returned = match (returned.strip_prefix('?'), unwrapped) {
                (Some(held), Some(_)) => held,
                (None, None) => returned,
                _ => return None,
            };
            // constraint: a PHP method that returns `static` gives an object of the class it was called on
            if returned != "static" {
                owner = returned;
            }
            if rest.is_empty() {
                return Some((strings.get(owner)?, site, tier));
            }
            owner = owner.strip_prefix("| ").unwrap_or(owner);
            (method, rest) = rest.strip_prefix("::")?.split_once("()")?;
        }
    }

    // constraint: a start with a `.` in it is a class a `new` names through a namespace, and no callee
    /// The owner that the path of `called` and `rest` gives, where its start calls a function or constructs a class.
    pub(crate) fn owner_of_a_path(
        &self,
        call: &Call,
        called: (&str, &str),
        rest: &str,
    ) -> Option<(Str, SymbolAt, u8)> {
        (!called.1.contains('.'))
            .then(|| self.returned_owner(call, (called, call.caller_at()), rest))
            .flatten()
            .or_else(|| self.constructed_owner(call, called, rest))
    }

    // constraint: a `new` on a class of a module outside the graph, or on one a file hands on from another under a new
    // name, binds no class, and a file of the graph can declare what it constructs
    /// The owner that the path of `called` and `rest` gives where it starts at a type a `new` constructs, read as an
    /// annotation at the call reads it.
    fn constructed_owner(
        &self,
        call: &Call,
        called: (&str, &str),
        rest: &str,
    ) -> Option<(Str, SymbolAt, u8)> {
        let ("", written) = called else {
            return None;
        };
        if !self.reads_types_through_imports() {
            return None;
        }
        let held = (self.type_in_the_graph(call.caller_at(), written, Meaning::Type))
            .filter(|held| held.tier == confidence::RECEIVER)?;
        let site = *held.types.first()?;
        if rest.is_empty() {
            return Some((held.name, site, held.tier));
        }
        let (method, rest) = rest.strip_prefix("::")?.split_once("()")?;
        let owner = self.graph.strings.resolve(held.name);
        self.returned_owner(call, ((owner, method), site), rest)
    }

    // constraint: where a path starts, its owner is the type of a value or a name a member is written on, a class, a
    // namespace or a module, which the path does not tell apart; past it, a type a file spells
    /// What `step`, a call of a path on its owner, binds.
    fn on_the_owner_of_a_path(&self, step: Call) -> Option<Bound> {
        let owner = step.receiver?;
        let on_the_type = self.on_a_union(step, owner);
        let bound = |on: Call| on.local.map(|at| (at, on.receiver_tier));
        bound(on_the_type).or_else(|| {
            if step.receiver_site != step.caller_at() {
                return None;
            }
            let on_the_name = Call {
                on_a_class: true,
                ..step
            };
            bound(self.on_a_union(on_the_name, owner)).or_else(|| self.through_binding(&step)?.ok())
        })
    }

    // constraint: a qualified name written inside a namespace is looked up from the scopes around the call outward, so
    // `time_internal::f` called inside `absl` names `absl::time_internal::f`; the caller's qualified name carries
    // those scopes, and the innermost one that names a definition the caller's file sees wins, ahead of the global
    // name the call spells, the outermost scope
    fn written_inside_an_enclosing_scope(&self, call: &Call) -> Option<SymbolAt> {
        let separator = self.conventions.scope_separator?;
        let strings = &self.graph.strings;
        let written = strings.resolve(call.callee);
        if call.written_from_root || !written.contains(separator) {
            return None;
        }
        let caller = call.caller_at();
        let mut scope = strings.resolve(self.graph.sym(caller).qualified_name);
        let mut name = String::new();
        while let Some((enclosing, _)) = scope.rsplit_once(separator) {
            name.clear();
            name.push_str(enclosing);
            name.push_str(separator);
            name.push_str(written);
            let seen = strings.get(&name).and_then(|qualified| {
                self.qualified_as(qualified)
                    .filter(|&at| self.is_candidate(call, at) && self.sees(call.file, at))
                    .min_by_key(|&at| self.graph.order_of(at))
            });
            if seen.is_some() {
                return seen;
            }
            scope = enclosing;
        }
        None
    }

    // constraint: code outside the graph can define a name the graph holds, so the one definition of a name that takes
    // a call's arguments is no likelier its callee, by the name alone, than the others were before the arguments ruled
    // them out: a native overload takes what no script function of its name does
    fn arguments_turn_one_away(&self, call: &Call, named: &[SymbolAt]) -> bool {
        self.overloads_can_lie_outside(call, named)
            && named.iter().any(|&at| {
                let symbol = self.graph.sym(at);
                self.is_call_target(symbol) && !Self::takes_the_arguments(call, symbol)
            })
    }

    // constraint: a DSHL script defines every macro it calls, so the macro left of those a call's arguments turn away
    // is the macro called, and not a guess among overloads the graph does not hold; a language that declares a
    // function's overloads beside it shows them all, but a definition left that takes any number counts nothing, so
    // the count did not rule out what that definition stands for
    fn overloads_can_lie_outside(&self, call: &Call, named: &[SymbolAt]) -> bool {
        call.arguments != 0
            && self.conventions.include_reach != IncludeReach::Script
            && (self.conventions.overloads == Overloads::Anywhere
                || named.iter().any(|&at| {
                    let symbol = self.graph.sym(at);
                    self.is_call_target(symbol)
                        && symbol.fewest_arguments() == 0
                        && symbol.most_arguments == u8::MAX
                }))
    }

    // constraint: a member call on a value of no known type binds another file's method by the name alone, and a method
    // of the name its own file defines, which the count turned away, is the likelier type of the value, so the method
    // the count left there is a guess
    fn arguments_turn_the_file_s_own_away(&self, call: &Call, (at, confidence): Bound) -> bool {
        self.conventions.overloads == Overloads::Together
            && call.receiver.is_some()
            && confidence < confidence::RECEIVER
            && at.file != call.file
            && (self
                .graph
                .in_file(self.named(call.callee), call.file)
                .iter())
            .any(|&own| {
                let symbol = self.graph.sym(own);
                self.is_call_target(symbol) && !Self::takes_the_arguments(call, symbol)
            })
    }

    pub(crate) fn takes_too_few_arguments(&self, call: &Call, named: &[SymbolAt]) -> bool {
        self.overloads_can_lie_outside(call, named)
            && named.iter().any(|&at| {
                let symbol = self.graph.sym(at);
                self.is_call_target(symbol) && Self::passes_too_many(call, symbol)
            })
    }

    pub(crate) fn candidates(&self, call: &Call) -> CandidateSet<'g> {
        let named = self.named(call.callee);
        let scoped = || {
            let gate = self.gate(call.file);
            let mut turned_away = self.arguments_turn_one_away(call, named);
            let targets = self
                .call_targets(call, named.iter().copied())
                .filter(|&at| {
                    let admitted = gate
                        .as_ref()
                        .is_none_or(|gate| gate.admits_at(self.graph, at));
                    turned_away |= !admitted;
                    admitted
                })
                .collect();
            CandidateSet::Own(Candidates::scanned(named, targets, turned_away))
        };
        if named.len() < INDEXED_FROM || self.binds_past_its_file(call) {
            return scoped();
        }
        let shared = self.shared_candidates(call, named);
        let caller = call.caller_at();
        let scope = self.holder(caller).unwrap_or(caller);
        let escaped = self.reaches_escaped_locals(call);
        if shared.locals.iter().any(|&local| {
            (escaped || local.file == call.file) && self.is_candidate_in((scope, call), local)
        }) {
            return scoped();
        }
        CandidateSet::Shared(shared)
    }

    // constraint: the files of one package are built with the same packages, so the candidates a caller's package
    // reaches are shared by its files, and share the index of every candidate of the name
    fn shared_candidates(&self, call: &Call, named: &'g [SymbolAt]) -> Rc<Candidates<'g>> {
        let every = derived(&self.candidates, (call.callee, call.form(), None), || {
            let mut turned_away = false;
            let overloads_can_lie_outside = self.overloads_can_lie_outside(call, named);
            let (locals, targets): (Vec<SymbolAt>, Vec<SymbolAt>) = named
                .iter()
                .copied()
                .filter(|&at| {
                    let symbol = self.graph.sym(at);
                    let target = self.is_call_target(symbol);
                    let takes = Self::takes_the_arguments(call, symbol);
                    turned_away |= overloads_can_lie_outside && target && !takes;
                    target
                        && takes
                        && self.is_of_the_call_s_form(call, symbol.kind)
                        && !self.names_a_type(call, symbol)
                        && self.answers_the_send(call, symbol)
                        && self.binds_if_made(symbol.kind, symbol.flags)
                })
                .partition(|&at| self.holder(at).is_some());
            let mut every = Candidates::indexed(self.graph, named, targets, locals);
            every.turned_away = turned_away;
            Rc::new(every)
        });
        let Some(gate) = self.gate(call.file) else {
            return every;
        };
        let key = (call.callee, call.form(), Some(gate.package));
        derived(&self.candidates, key, || {
            let targets = (every.targets.iter().copied())
                .filter(|&at| gate.admits_at(self.graph, at))
                .collect();
            Rc::new(every.gated(targets, gate))
        })
    }

    /// The packages a call in `file` binds a definition of by its name alone, where its resolver read the packages
    /// the file's package is built with; `None` admits every package.
    pub(crate) fn gate(&self, file: u32) -> Option<Gate<'g>> {
        let package = self.graph.file(file).package?;
        Some(Gate {
            package,
            reached: self.graph.built_with(package)?,
        })
    }

    fn resolve_by_name(&self, call: &Call) -> Result<Bound, Miss> {
        let outer = self.passed_over_the_caller.replace(false);
        let bound = self.resolve_by_scope_or_name(call);
        if !self.passed_over_the_caller.replace(outer) {
            return bound;
        }
        let (at, _) = bound?;
        if self.own_member_behind_a_field(call, at) {
            return Err(Miss::NotAdmitted);
        }
        Ok((at, confidence::FIRST_PARTY))
    }

    fn resolve_by_scope_or_name(&self, call: &Call) -> Result<Bound, Miss> {
        if self.conventions.free_functions == FreeFunctions::OwnNamespaceFirst
            && call.receiver.is_none()
        {
            return self.function_of_the_full_name(call);
        }
        let candidates = self.candidates(call);
        if self.constructs_through_the_library(call) {
            return self.construction_in_the_library(call, &candidates);
        }
        let on_a_value;
        let call = match self.member_of_a_reached_owner(call, &candidates) {
            OwnerMember::Member(at) => return Ok((at, confidence::RECEIVER)),
            OwnerMember::Ambiguous => return Err(Miss::Ambiguous),
            OwnerMember::Outside => return Err(Miss::Undefined),
            OwnerMember::Elsewhere => {
                if let Some(class) = self.class_declared(call, &candidates) {
                    return Ok((class, confidence::RECEIVER));
                }
                on_a_value = Call {
                    receiver: Some(Str::EMPTY),
                    ..*call
                };
                &on_a_value
            }
            OwnerMember::NotDeclared => call,
        };
        if let Some(bound) = self.through_the_receiver_s_owner(call, &candidates) {
            return bound;
        }
        self.bound_by_name(call, &candidates)
            .and_then(|(at, tier)| {
                let is_near = at.file == call.file || self.owner(at) == call.receiver;
                if is_near && self.is_a_namesake_beside_the_union(call, at) {
                    return Err(Miss::NotAdmitted);
                }
                // constraint: HLSL rejects a recursive call (DXC `Sema/SemaHLSLDiagnoseTU.cpp:676-689`), so a member
                // call its name alone binds to its caller calls a method of an operand whose type the graph does not
                // hold; a bare call that binds its caller names another overload, which the overload rule answers
                if (self.conventions.recursion == Recursion::Rejected
                    && call.receiver.is_some()
                    && at == call.caller_at())
                    || (self.rules_out_a_member_bound_by_name(call, tier)
                        && !self.extends_a_type_outside(call, at))
                {
                    Err(Miss::NotAdmitted)
                } else if tier == confidence::SAME_FILE && self.guesses_in_the_file(call) {
                    Ok((at, self.guess_in_the_file(call, at)))
                } else {
                    Ok((at, self.library_guess_or(call, at, tier)))
                }
            })
    }

    /// Whether `call` is on a value of no known type in a language where the caller's own file does not settle it.
    fn guesses_in_the_file(&self, call: &Call) -> bool {
        self.conventions.calls_on_values == CallsOnValues::GuessedInFile
            && call.receiver == Some(Str::EMPTY)
    }

    /// The confidence at which the definition of its own file at `at` answers `call`, made on a value of no known type.
    fn guess_in_the_file(&self, call: &Call, at: SymbolAt) -> u8 {
        let caller = call.caller_at();
        let owner = self.owner(at);
        if at == caller || owner.is_some() && owner == self.owner(caller) {
            confidence::FIRST_PARTY
        } else {
            confidence::UNIQUE
        }
    }

    /// Whether a type of the union `call` is made on owns `at`, or inherits a member of the owner of `at`.
    pub(crate) fn is_owned_in(&self, call: Call, at: SymbolAt) -> bool {
        let Some((owner, union)) = self.owner(at).zip(call.receiver) else {
            return false;
        };
        let names_the_owner = |name| {
            owner == name
                || (self.conventions.owner_chain_separator)
                    .is_some_and(|separator| self.chain_ends_in(owner, name, separator))
        };
        self.held_types(call.receiver_site, union, call.receiver_meaning())
            .iter()
            .any(|held| {
                names_the_owner(held.name) && held.types.iter().any(|ty| ty.file == at.file)
            })
            || (self.members_on(call, union))
                .filter_map(|(_, member)| member)
                .any(|(member, _)| member.file == at.file && self.owner(member) == Some(owner))
    }

    // constraint: a type the union names declares every member a call on it reaches, or a type above it does, so
    // another definition of the caller's file, or a member of another type of its name, is a namesake; an alias can
    // name a type the graph does not hold, so it turns nothing away
    /// Whether `at` answers a call on a union by its name alone: no type above one of the union's types owns it.
    fn is_a_namesake_beside_the_union(&self, call: &Call, at: SymbolAt) -> bool {
        let ReceiverType::Undeclaring(union) = call.receiver_type else {
            return false;
        };
        !self
            .held_types(call.receiver_site, union, call.receiver_meaning())
            .iter()
            .any(|held| {
                held.types.iter().any(|&ty| {
                    self.graph.sym(ty).kind == SymbolKind::TypeAlias || self.has_owner_above(ty, at)
                })
            })
    }

    fn bound_by_name(&self, call: &Call, candidates: &Candidates<'_>) -> Result<Bound, Miss> {
        let reach = self.reach(call, candidates);
        let reach = reach.as_ref();
        let path = (call, self.module_path(call));

        if self.names_a_class_outside_the_graph(call) {
            return Err(self.unadmitted(call));
        }
        if let Some(at) =
            self.same_file_target(path, candidates.in_file(self.graph, call.file), reach)
        {
            return Ok((at, confidence::SAME_FILE));
        }
        if let Some(at) = self.member_a_bare_call_names(call, candidates) {
            return Ok((at, confidence::INCLUDE));
        }
        if call.receiver.is_none() && self.imports_from_outside(call) {
            return Err(Miss::ExternalImport);
        }
        if call.receiver.is_none()
            && let Some(at) = self.dot_imported(candidates, call.file, Pick::FreeTarget(call))
        {
            return Ok((at, confidence::IMPORT));
        }
        if call.receiver.is_none()
            && let Ok(bound) =
                self.globbed_by_module(call, (call.file, call.callee), &mut Vec::new())
        {
            return Ok(bound);
        }
        if self.conventions.directory_packages
            && let Some(at) = self.scoped_target(
                call,
                self.in_package_of(candidates, call.caller_at()).into_iter(),
                reach,
            )
        {
            return Ok((at, confidence::PACKAGE));
        }
        // constraint: where a package is a directory, a bare call names its own package or a dot import, which the
        // tiers above read, and only a qualifier reaches another package
        if self.conventions.directory_packages && call.receiver.is_none() {
            return Err(self.unadmitted(call));
        }
        if let Some(at) = self
            .included(call, candidates, reach)
            .filter(|&at| self.path_names(path, at))
        {
            let guess = (at, confidence::FIRST_PARTY);
            return Ok(if self.guesses_the_included_member(call, at, candidates) {
                self.member_of_the_caller_s_owner(call, candidates)
                    .unwrap_or(guess)
            } else if self.another_include_offers_a_type(call, at) {
                guess
            } else {
                (at, confidence::INCLUDE)
            });
        }
        if !call.names_a_runtime_method
            && let Some(at) = self.re_exported(call)
        {
            return Ok((at, confidence::RE_EXPORT));
        }
        self.resolve_outside_scope(call, candidates, reach)
            .and_then(|bound| {
                if self.path_names(path, bound.0) {
                    Ok(bound)
                } else {
                    Err(Miss::NotAdmitted)
                }
            })
    }

    // constraint: a Rust macro is in scope inside its own crate, by text order, and elsewhere only through a path or a
    // `use`, which the tiers above read, so a macro invocation binds by its name alone only a macro of the caller's
    // package, the files the package of the caller's file names, or of no package where that file names none
    fn in_the_caller_s_package<'c>(
        &self,
        call: &Call,
        candidates: &Candidates<'c>,
    ) -> Candidates<'c> {
        let package = self.graph.file(call.file).package;
        let in_the_package = (candidates.targets.iter().copied())
            .filter(|&at| self.graph.file(at.file).package == package)
            .collect();
        Candidates::scanned(candidates.named, in_the_package, false)
    }

    fn resolve_outside_scope(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        reach: Option<&Reach>,
    ) -> Result<Bound, Miss> {
        let in_the_package;
        let candidates = if call.binds_apart {
            in_the_package = self.in_the_caller_s_package(call, candidates);
            &in_the_package
        } else {
            candidates
        };
        let nameable = self.nameable_by(call, Cow::Borrowed(&candidates.targets));
        let targets = nameable.iter().copied();
        let shape = self.shape(call, &targets, reach);
        if !targets.clone().any(|at| self.admits(&shape, at)) {
            return Err(self.unadmitted(call));
        }
        if let Some(bound) = self.member_of_the_caller_s_owner(call, candidates) {
            return Ok(bound);
        }
        // constraint: a name that packages the caller's is not built with also define is no project's own, so its one
        // callable within reach is no likelier the callee than its namesakes are, as `Ok` or `finish` in a registry
        let one_callable = || {
            self.one_callable(&shape, targets.clone())
                .filter(|_| !candidates.turned_away)
        };
        // constraint: a runtime method's name says nothing of which type the value is, so a member of the name binds
        // only where scope reaches it, or as the name's one callable when the receiver spells its owner
        if call.names_a_runtime_method {
            return one_callable()
                .filter(|&at| {
                    self.receiver_spells_owner(call, at) && self.can_bind_by_name(call, at)
                })
                .map(|at| (at, confidence::UNIQUE))
                .ok_or(Miss::NotAdmitted);
        }
        match one_callable().filter(|_| self.bodies_values(call, candidates).next().is_none()) {
            Some(at) if !self.can_bind_by_name(call, at) => Err(Miss::NotAdmitted),
            Some(at) if self.is_pasted_where_called(call, at) => Ok((at, confidence::UNIQUE)),
            Some(_) => Err(Miss::NotIncluded),
            None => self
                .one_type_outside_tests(call, &shape, targets)
                .filter(|&at| self.is_in_the_caller_s_scope(call, at))
                .or_else(|| self.offered_where_pasted(call, candidates, reach))
                .map(|at| (at, confidence::UNIQUE))
                .or_else(|| {
                    self.resolve_by_proximity(call, candidates, reach)
                        .filter(|&(at, _)| self.can_bind_by_name(call, at))
                })
                .or_else(|| {
                    self.exact_scalar_overload(call)
                        .map(|at| (at, confidence::INCLUDE))
                })
                .ok_or(Miss::Ambiguous),
        }
    }

    // constraint: a module keeps its top-level declarations in an environment of its own, and another module names
    // only what it exports (`ecma262` InitializeEnvironment), so a bare call names none another file keeps, and the
    // caller's own file binds before the tiers that read this; a call on a value or of one may reach one through the
    // value, and the argument counts that turn a call away need none of this, as a TS/JS definition records no count
    pub(crate) fn is_kept_from(&self, call: &Call, at: SymbolAt) -> bool {
        if call.receiver.is_some() || call.calls_a_value {
            return self.is_out_of_a_call_s_name(call, at);
        }
        self.is_private_to_its_file(at)
            || self.imports_function(call.file, at) == Some(false)
            || self.extends_no_receiver_in_scope(call, at)
    }

    /// Whether the file of `at` is a module that does not export it.
    fn is_private_to_its_file(&self, at: SymbolAt) -> bool {
        !self.graph.sym(at).exported() && self.graph.exports_only(at.file)
    }

    // constraint: a Kotlin file's scope holds the functions of its own package, those it imports and those of the
    // packages the compiler imports into every file, `ImportingScopes.kt`:45-111 (`computeImportingScopes`)
    /// Whether `file` imports the function at `at`, by its name or with its package, under
    /// [`FreeFunctions::Imported`]; `None` for a function of the file's own package, and for any other definition.
    pub(crate) fn imports_function(&self, file: u32, at: SymbolAt) -> Option<bool> {
        let FreeFunctions::Imported(defaults) = self.conventions.free_functions else {
            return None;
        };
        let symbol = self.graph.sym(at);
        let package = self.graph.file(at.file).package;
        let caller = self.graph.file(file);
        if symbol.kind != SymbolKind::Function || package == caller.package {
            return None;
        }
        let defaults = (defaults.0)(self.graph.strings.resolve(caller.path));
        let imported = |&name: &Str| name == symbol.qualified_name || Some(name) == package;
        Some(
            self.bindings(file).dot_names.iter().any(imported)
                || package
                    .is_some_and(|package| defaults.contains(&self.graph.strings.resolve(package))),
        )
    }

    // constraint: an import names a member of an object or a companion object by its path, Kotlin specification
    // `packages.md`:32-34
    /// Whether an import of `file` names the member at `at` by its path.
    pub(crate) fn imports_a_member(&self, file: u32, at: SymbolAt) -> bool {
        let qualified = self.graph.sym(at).qualified_name;
        self.bindings(file).dot_names.contains(&qualified)
    }

    // constraint: a variable or a constant a body declares, and a function one declares where values carry it out of
    // the body, is no candidate of a bare call outside that body, yet where values are call targets it shows that a
    // call of its name may call a value the graph does not follow, so it keeps a callable from being the one of its
    // name wherever it would count as a candidate; a call apart or a method call calls no value. A member call counts
    // the free functions of its name against the one callable of the name, and so it counts a body's function where it
    // takes a member alone
    pub(crate) fn bodies_values<'c>(
        &'c self,
        call: &Call,
        candidates: &'c Candidates<'_>,
    ) -> impl Iterator<Item = SymbolAt> + 'c {
        let indexed = candidates.holds_locals_apart();
        let counts_functions =
            call.receiver.is_some() && self.conventions.member_calls == MemberCalls::Members;
        let calls_no_value =
            !self.conventions.values_are_call_targets || call.binds_apart || call.calls_a_method;
        let held_apart = if calls_no_value && !counts_functions {
            &[][..]
        } else if indexed {
            &candidates.locals[..]
        } else {
            candidates.named
        };
        let counts_functions = counts_functions
            || matches!(
                self.conventions.local_functions,
                LocalFunctions::CarriedByValues
            ) && !self.reaches_escaped_locals(call);
        held_apart.iter().copied().filter(move |&at| {
            let symbol = self.graph.sym(at);
            symbol.owner.is_none()
                && (is_value(symbol.kind)
                    || (counts_functions && symbol.kind == SymbolKind::Function))
                && (indexed || self.holder(at).is_some())
        })
    }

    // constraint: a name an import of code outside the repository binds holds that code, so a bare call of it that the
    // caller's own file does not answer binds nothing the graph holds, as `useState()` with `useState` from `react`;
    // the file answers it where a definition nested in the caller shadows the import, or where a test hook such as
    // `beforeEach` is named for itself; where a package is a directory, an import binds the package and never a name a
    // bare call spells
    fn imports_from_outside(&self, call: &Call) -> bool {
        !self.conventions.directory_packages
            && !self.graph.file(call.file).bindings.is_empty()
            && self.binding(call.file, call.callee) == Some(None)
    }

    // constraint: a Java identifier may hold `$`, JLS 3.8, where a PHP value starts with it, so `$` stays in a class's
    // name only where the name is written from the root with `.`; a C# generic type's name ends in a backtick and its
    // count of type parameters, as its documentation ID writes it, C# standard `documentation-comments.md`:761
    /// Whether the call's receiver is a bare name that the language writes only for a class, or a class's name written
    /// from the root, and no type the graph holds is named.
    fn names_a_class_outside_the_graph(&self, call: &Call) -> bool {
        let (BareReceivers::Classes(keywords), Some(receiver)) =
            (self.conventions.bare_receivers, call.receiver)
        else {
            return false;
        };
        let written = self.graph.strings.resolve(receiver);
        !written.is_empty()
            && written.bytes().all(|byte| {
                !byte.is_ascii()
                    || byte.is_ascii_alphanumeric()
                    || b"_\\.`".contains(&byte)
                    || (byte == b'$' && written.starts_with('.'))
            })
            && !keywords
                .iter()
                .any(|keyword| keyword.eq_ignore_ascii_case(written))
            && !self
                .named(receiver)
                .iter()
                .any(|&at| self.graph.sym(at).kind.is_type())
            && self.class_from_the_root(call, receiver).is_none()
    }

    // constraint: under any reading but `Declared`, the signature of the parent's method decides what a method stands
    // for, and the graph holds no signature of a method outside it
    /// The type outside the graph that `call` is made on a value of, spelled as the types of the graph that write it as
    /// a parent spell it under [`ParentSpelling::FromRoot`], where [`Implements::Declared`] lets a method stand for one
    /// of that type by its name alone. `None` for a call on the class itself, for a type whose last name no file writes
    /// as a parent, and where the caller constructs that very type: the value is one of it, and of no type below it.
    pub(crate) fn outside_type(&self, call: &Call) -> Option<Str> {
        if self.conventions.parent_spelling != ParentSpelling::FromRoot
            || self.conventions.implements != Implements::Declared
            || call.on_a_class
            || !self.names_a_class_outside_the_graph(call)
        {
            return None;
        }
        let strings = &self.graph.strings;
        let written = strings.resolve(call.receiver?);
        let outside = strings.get(written.strip_prefix(QUALIFIER_SEPARATORS)?)?;
        let key = self.graph.listing_key(outside)?;
        let file = self.graph.file(call.file);
        let constructs_it = || {
            file.calls[file.calls_by(call.caller)].iter().any(|made| {
                made.receiver == call.receiver
                    && self.conventions.constructor == Some(strings.resolve(made.callee))
            })
        };
        (!self.graph.parenting_files(key).is_empty() && !constructs_it()).then_some(outside)
    }

    // constraint: a type the graph does not hold, from the standard library, the prelude or a crate outside the tree,
    // has no member in the graph, and a module the caller includes is no scope its name is looked up in, so a call
    // through it that no member of the owner binds binds nothing; nor does a call through an owner whose members of
    // the name lie only in packages the caller's is not built with, as `Vec::new()` beside a crate's own `Vec`; nor
    // does a call a field answers, since the name tiers would bind the member it hides or a namesake
    fn through_the_receiver_s_owner(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> Option<Result<Bound, Miss>> {
        if let Some(package) = self.package_named(call) {
            return Some(self.function_of(package, call));
        }
        // constraint: no type of the union declares the member, so an owner of the name that holds one is a namesake
        if !matches!(
            call.receiver_type,
            ReceiverType::Undeclaring(_) | ReceiverType::NoClass
        ) && let Some(at) = self.member_of_the_receiver_s_owner(call, candidates)
        {
            return Some(if self.graph.sym(at).kind == SymbolKind::Field {
                Err(Miss::NotAdmitted)
            } else {
                let class = (self.named_receiver(call))
                    .filter(|_| self.modules_are_namespaces())
                    .and_then(|receiver| self.receiver_class(call, receiver));
                Ok((
                    at,
                    class.map_or(confidence::RECEIVER, |class| self.member_tier(class, at)),
                ))
            });
        }
        (call.receiver_type == ReceiverType::Outside
            || self.names_a_type_outside_the_graph(call)
            || self.owned_out_of_reach(call, candidates)
            || self.inherits_from_outside_the_graph(call, candidates)
            || self.constructs_a_class_written_from_the_root(call))
        .then(|| Err(self.unadmitted(call)))
    }

    // constraint: a construction runs the constructor of its class's own table, and nothing where the table holds none,
    // so another class's constructor never answers it
    fn constructs_a_class_written_from_the_root(&self, call: &Call) -> bool {
        self.conventions.constructor == Some(self.graph.strings.resolve(call.callee))
            && self
                .named_receiver(call)
                .is_some_and(|receiver| self.class_from_the_root(call, receiver).is_some())
    }

    /// Whether a call that bound nothing runs the constructor of a construction of a class the graph does not hold,
    /// which the file's call just before it names: the class's last name on the class written from the root. The
    /// class's call stands for the site, so the counts of the calls that bound nothing leave this one out, and a
    /// constructor called by hand stays among them.
    pub(crate) fn constructs_outside_the_graph(&self, site: Site, call: &Call) -> bool {
        let Entry::Call(index) = site.entry() else {
            return false;
        };
        let strings = &self.graph.strings;
        self.conventions.constructor == Some(strings.resolve(call.callee))
            && self.names_a_class_outside_the_graph(call)
            && index.checked_sub(1).is_some_and(|before| {
                let class = self.graph.file(call.file).calls[before as usize];
                class.receiver.is_some_and(|receiver| {
                    let written = strings.resolve(receiver);
                    written.starts_with(QUALIFIER_SEPARATORS)
                        && written.rsplit(QUALIFIER_SEPARATORS).next()
                            == Some(strings.resolve(class.callee))
                })
            })
    }

    // constraint: a field or a property of the name is no method the arguments or a gate turn away, and a lookup the
    // call invokes drops every member that cannot be invoked, C# standard `expressions.md`:397-409
    fn owned_out_of_reach(&self, call: &Call, candidates: &Candidates<'_>) -> bool {
        candidates.turned_away
            && call.receiver.is_some_and(|receiver| {
                (self.named(call.callee).iter()).any(|&at| {
                    let symbol = self.graph.sym(at);
                    symbol.owner == Some(receiver) && self.is_call_target(symbol)
                })
            })
    }

    /// Whether the call goes through a type path, a receiver whose last segment is written capitalised where only a
    /// module's path reaches a free function, and the graph holds neither a type nor a value of that name that the
    /// caller's package can reach. A value a macro writes counts only under a method call: rust-analyzer's `sym::Box`
    /// is no receiver of `Box::new()`.
    fn names_a_type_outside_the_graph(&self, call: &Call) -> bool {
        let (MemberCalls::ModulePaths, Some(separator), Some(receiver)) = (
            self.conventions.member_calls,
            self.conventions.owner_chain_separator,
            call.receiver,
        ) else {
            return false;
        };
        let written = self.graph.strings.resolve(receiver);
        let last = written.rsplit(separator).next().unwrap_or(written);
        if !last.starts_with(|first: char| first.is_ascii_uppercase())
            || !last
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return false;
        }
        let gate = self.gate(call.file);
        self.graph.strings.get(last).is_none_or(|last| {
            !self.named(last).iter().any(|&at| {
                let symbol = self.graph.sym(at);
                (symbol.kind.is_type()
                    || (is_value(symbol.kind) && (call.calls_a_method || !symbol.flags.is_made())))
                    && gate
                        .as_ref()
                        .is_none_or(|gate| gate.admits_at(self.graph, at))
            })
        })
    }

    // constraint: a method call on a value the graph cannot type, a name after its `.` or an expression's empty
    // receiver, holds no type the graph can tell from one outside the tree
    fn names_a_library_method_on_a_value(&self, call: &Call, at: SymbolAt) -> bool {
        let strings = &self.graph.strings;
        call.calls_a_method
            && call.receiver.is_some_and(|receiver| {
                let written = strings.resolve(receiver);
                written.is_empty() || written.starts_with('.')
            })
            && (self.conventions.library_methods)
                .binary_search(&strings.resolve(call.callee))
                .is_ok()
            && !self.receiver_spells_owner(call, at)
    }

    /// Whether the receiver of `call` rules out a member that `tier` bound by its name: a value from outside the graph
    /// at every tier, and at the caller's own file a name that, of the graph's types, only aliases of other files bear.
    // constraint: a file names the types it declares by their own names, and a type it declares is not what an alias it
    // takes from another file stands for: none of 65 sampled calls on such an alias ran a member of the caller's file
    fn rules_out_a_member_bound_by_name(&self, call: &Call, tier: u8) -> bool {
        call.receiver_type == ReceiverType::ValueFromOutside
            || (tier == confidence::SAME_FILE
                && call.calls_a_method
                && self.conventions.member_calls == MemberCalls::ModulePaths
                && call.receiver.is_some_and(|receiver| {
                    self.names_an_alias(receiver, |alias| alias.file != call.file)
                }))
    }

    /// Whether the graph holds a type alias of the name `receiver` and no other type of it, and every one `is_meant`.
    fn names_an_alias(&self, receiver: Str, is_meant: impl Fn(SymbolAt) -> bool) -> bool {
        let mut types = self.named_types(receiver).peekable();
        types.peek().is_some()
            && types.all(|at| self.graph.sym(at).kind == SymbolKind::TypeAlias && is_meant(at))
    }

    /// Whether `call` is an attribute write, by [`Conventions::setter_suffix`], on a receiver that names no type: an
    /// expression's empty receiver or a name in lower case.
    fn writes_on_a_value(&self, call: &Call) -> bool {
        let strings = &self.graph.strings;
        let is_setter = self.conventions.setter_suffix.is_some_and(|suffix| {
            let callee = strings.resolve(call.callee);
            callee.strip_suffix(suffix).is_some_and(|attribute| {
                attribute.ends_with(|last: char| last.is_alphanumeric() || last == '_')
            })
        });
        is_setter
            && call.receiver.is_some_and(|receiver| {
                let written = strings.resolve(receiver);
                written.is_empty()
                    || written.starts_with(|first: char| first.is_lowercase() || first == '_')
            })
    }

    /// The confidence of a guess where `call` names a library method on a value and its receiver does not spell
    /// the owner of `at`, and `tier` otherwise. In the caller's own file it guesses only a member of the caller's own
    /// owner, where the call names a library method or the caller itself, and any member where the call names a runtime
    /// method on an expression.
    fn library_guess_or(&self, call: &Call, at: SymbolAt, tier: u8) -> u8 {
        let guessed = if tier == confidence::SAME_FILE {
            self.reaches_its_own_owner_through_a_value(call, at)
                || self.calls_a_runtime_method_on_an_expression(call)
        } else {
            self.names_a_library_method_on_a_value(call, at)
        };
        if guessed {
            confidence::FIRST_PARTY
        } else {
            tier
        }
    }

    // constraint: an expression whose type neither the file nor a path of calls shows gives a runtime type's value most
    // often where the call names a method of one, `push` on `self.slots.lock().unwrap()`: 138 of 174 sampled calls that
    // bound a member of the caller's file so ran another method, as did all 8 that name what a runtime type gives only
    // as a function of its own, `new` or `from`
    fn calls_a_runtime_method_on_an_expression(&self, call: &Call) -> bool {
        call.calls_a_method
            && call.names_a_runtime_method
            && self.conventions.member_calls == MemberCalls::ModulePaths
            && call.receiver == Some(Str::EMPTY)
    }

    // constraint: where a call on `self` names the caller's owner, a method call that binds a member of that owner
    // through a value the graph cannot type, or a type alias the graph does not follow to its type, reaches it through
    // a field, a local or an element, which most often holds another type: a library type's method of the name, as
    // `child.wait()` in `Client::wait`, or a wrapped value's method of the caller's own name
    fn reaches_its_own_owner_through_a_value(&self, call: &Call, at: SymbolAt) -> bool {
        let (caller, target) = (self.graph.sym(call.caller_at()), self.graph.sym(at));
        let (true, Some(receiver), MemberCalls::ModulePaths) = (
            call.calls_a_method,
            call.receiver,
            self.conventions.member_calls,
        ) else {
            return false;
        };
        if target.owner.is_none() || target.owner != caller.owner {
            return false;
        }
        let strings = &self.graph.strings;
        let written = strings.resolve(receiver);
        let untyped = written.is_empty()
            || written.starts_with('.')
            || self.names_an_alias(receiver, |_| true);
        let library = (self.conventions.library_methods)
            .binary_search(&strings.resolve(call.callee))
            .is_ok();
        untyped
            && (library || target.qualified_name == caller.qualified_name)
            && !self.receiver_spells_owner(call, at)
    }

    // constraint: test code is built apart from the code it tests, so of the definitions a call reaches by name alone,
    // a test one binds a call from test code alone; it still counts among them, so a name test code shares, often a
    // stub of a builtin or of a library outside the graph, is no surer to mean another definition of it
    fn can_bind_by_name(&self, call: &Call, at: SymbolAt) -> bool {
        (!self.graph.flags(at).is_test() || self.graph.flags(call.caller_at()).is_test())
            && self.is_in_the_caller_s_scope(call, at)
    }

    // constraint: where only includes put a definition in a file's scope, a bare call of a name its file does not reach
    // means a namesake outside the graph, a native overload most often, and no definition the tree happens to hold
    fn is_in_the_caller_s_scope(&self, call: &Call, at: SymbolAt) -> bool {
        let Some(everywhere) = self.conventions.module_seen_everywhere else {
            return true;
        };
        call.receiver.is_some()
            || self.is_file_of_module(at.file, everywhere)
            || self.reaches(call.file, at.file)
    }

    fn is_file_of_module(&self, file: u32, module: &str) -> bool {
        let package = self.graph.file(file).package;
        package.is_some_and(|package| self.graph.strings.resolve(package) == module)
    }

    // constraint: where includes paste text, a call sees only what its translation unit pastes in, so the one callable
    // of a name binds where the caller's file, or a file that includes it directly, reaches that callable or a
    // declaration of it; elsewhere the name is most often one the platform or the toolchain declares, an SSE intrinsic
    // or a C library function, of which the tree holds a shim
    fn is_pasted_where_called(&self, call: &Call, at: SymbolAt) -> bool {
        if self.conventions.include_reach != IncludeReach::Transitive
            || self.reaches(call.file, at.file)
        {
            return true;
        }
        let declarations = self.declarations(at);
        let reaches = |file: u32| {
            self.reaches(file, at.file)
                || declarations
                    .iter()
                    .any(|declaration| self.reaches(file, declaration.file))
        };
        reaches(call.file) || self.graph.includers_of(call.file).any(reaches)
    }

    // constraint: a bare call in a file a script includes binds what each includer's own call binds through its
    // includes: the first of the overloads one direct include defines, else of the one file its includes reach in turn
    fn offered_where_pasted(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        reach: Option<&Reach>,
    ) -> Option<SymbolAt> {
        if self.conventions.include_reach != IncludeReach::Script || call.receiver.is_some() {
            return None;
        }
        let offered_to = |includer: u32| {
            let includes = self.includes(includer);
            let defined =
                (includes.iter()).map(|&included| candidates.in_file(self.graph, included));
            let direct = self.offered(call, reach, defined);
            if direct != Scoped::Nothing {
                return direct;
            }
            let closure = self.closure(includer);
            let reached = (candidates.named)
                .chunk_by(|left, right| left.file == right.file)
                .filter(|defined| closure.binary_search(&defined[0].file).is_ok());
            self.offered(call, reach, reached)
        };
        self.offered_by_includers(call.file, offered_to)
    }

    // constraint: a script pastes a file it includes at the include, so the included file sees what the includer's
    // includes define; the name binds only where every includer that offers a definition offers the same one; an
    // includer pasted in turn into the files including it sees what they paste before it, so where no includer offers
    // one, the files further up do, each once and each path up as far as its first file that offers one, under the same
    // agreement whatever the length of the paths
    /// The one definition that `offered_to` gives for the files including `pasted`, directly or else further up.
    pub(crate) fn offered_by_includers(
        &self,
        pasted: u32,
        offered_to: impl Fn(u32) -> Scoped,
    ) -> Option<SymbolAt> {
        let mut offered = None;
        for includer in self.graph.includers_of(pasted) {
            match offered_to(includer) {
                Scoped::Nothing => {}
                Scoped::One(at) if offered.is_none_or(|bound| bound == at) => offered = Some(at),
                Scoped::One(_) | Scoped::Several => return None,
            }
        }
        if offered.is_some() {
            return offered;
        }
        let mut visited: HashSet<u32, FixedState> = HashSet::default();
        visited.insert(pasted);
        visited.extend(self.graph.includers_of(pasted));
        let mut pending: Vec<u32> = (self.graph.includers_of(pasted))
            .flat_map(|includer| self.graph.includers_of(includer))
            .filter(|&file| visited.insert(file))
            .collect();
        while let Some(file) = pending.pop() {
            match offered_to(file) {
                Scoped::Nothing => pending.extend(
                    (self.graph.includers_of(file)).filter(|&includer| visited.insert(includer)),
                ),
                Scoped::One(at) if offered.is_none_or(|bound| bound == at) => offered = Some(at),
                Scoped::One(_) | Scoped::Several => return None,
            }
        }
        offered
    }

    // constraint: PHP holds one function of a full name (`do_bind_function`, `Zend/zend_compile.c`). It looks a plain
    // name up in the namespace of its file, and only where that holds none outside every namespace
    // (`ZEND_INIT_NS_FCALL_BY_NAME`, `Zend/zend_vm_def.h`), in any letter case (`zend_add_ns_func_name_literal`,
    // `Zend/zend_compile.c`). PHP's own functions stand outside every namespace, where a function of the graph can be a
    // stub or a polyfill of one
    /// What a bare call binds under [`FreeFunctions::OwnNamespaceFirst`]: a function of the full name that the callee
    /// spells from the root, or for any other callee one of the caller's namespace, else one outside every namespace.
    fn function_of_the_full_name(&self, call: &Call) -> Result<Bound, Miss> {
        let written = self.graph.strings.resolve(call.callee);
        let (namespace, name) = written.strip_prefix('\\').map_or_else(
            || {
                let caller = call.caller_at();
                let body = self.holder(caller).unwrap_or(caller);
                let own = self.graph.qualifier(self.class_of(body).unwrap_or(body));
                (own.unwrap_or_default(), written)
            },
            |rooted| rooted.split_at(rooted.len() - last_segment(rooted).len()),
        );
        let named = self.graph.named_as(name);
        let functions = |namespace: &str| -> Vec<SymbolAt> {
            let of_the_name = named.iter().copied().filter(|&at| {
                self.graph.sym(at).kind == SymbolKind::Function
                    && (self.graph.qualifier(at))
                        .is_some_and(|own| own.eq_ignore_ascii_case(namespace))
                    && self.can_bind_by_name(call, at)
            });
            self.call_targets(call, of_the_name).collect()
        };
        let mut meant = functions(namespace);
        if let ([at], false) = (&*meant, namespace.is_empty()) {
            return Ok((*at, confidence::QUALIFIED));
        }
        if meant.is_empty() && name == written {
            meant = functions("");
        }
        self.bound_by_name(call, &Candidates::scanned(&meant.clone(), meant, false))
    }

    // constraint: a type test code defines stands in for the type outside test code that it shares the name of, or
    // holds a test's fixture, which code outside test code never constructs
    fn one_type_outside_tests(
        &self,
        call: &Call,
        shape: &Shape,
        targets: impl Iterator<Item = SymbolAt> + Clone,
    ) -> Option<SymbolAt> {
        if self.graph.flags(call.caller_at()).is_test() {
            return None;
        }
        self.one_callable(shape, targets.filter(|&at| !self.graph.flags(at).is_test()))
            .filter(|&at| self.graph.sym(at).kind.is_type() || self.constructor_types(at).is_some())
    }

    fn through_binding(&self, call: &Call) -> Option<Result<Bound, Miss>> {
        let Some(receiver) = call.receiver else {
            return (self.default_import(call))
                .map(|default| self.default_export(call, default))
                .or_else(|| self.imported_name(call));
        };
        if self.a_body_imports_from_outside(call.caller_at(), receiver) {
            return Some(Err(Miss::ExternalImport));
        }
        let Some((binding, source)) = self.module_binding(call.file, receiver) else {
            if let Some(at) =
                self.required_definition(call.file, (receiver, call.callee), Pick::FreeTarget(call))
            {
                return Some(Ok((at, confidence::IMPORT)));
            }
            if receiver != Str::EMPTY
                && self.reads_types_through_imports()
                && let Some(bound) = self.target_through_an_import(call, receiver)
            {
                return Some(Ok(bound));
            }
            return self.through_declared_module(call, receiver);
        };
        let Some(target) = binding else {
            // constraint: a Go file includes each package it imports, so a package named as an external import is not
            // that import
            let required = (self.reads_modules())
                .then(|| self.required_module(call.file, receiver))
                .flatten();
            let module = required.or_else(|| self.declared_module(call.file, source));
            return Some(module.map_or(Err(Miss::ExternalImport), |module| {
                self.module_definition(call, module)
            }));
        };
        if let Some(module) = self.graph.slot_of(target) {
            return (self.attribute_of_a_module(call, module))
                .or_else(|| self.module_export(call, module).ok().map(Ok));
        }
        Some(
            self.imported(
                &self.candidates(call),
                (call.file, Some(target)),
                Pick::FreeTarget(call),
            )
            .ok_or(Miss::NotExported),
        )
    }

    /// What `call`, on a name an import binds to the module's file `module`, binds under [`ModuleMembers::Reached`].
    fn attribute_of_a_module(&self, call: &Call, module: u32) -> Option<Result<Bound, Miss>> {
        let ModuleMembers::Reached(fallback) = self.conventions.module_members else {
            return None;
        };
        let held = self.module_export(call, module);
        let miss = match held {
            Ok(value) if is_value(self.graph.sym(value.0).kind) => {
                let mut held = *call;
                held.callee = self.graph.sym(value.0).name;
                return Some(Ok(self.reached_from(&held, value.0.file).unwrap_or(value)));
            }
            Ok(_) => return Some(held),
            Err(miss) => miss,
        };
        if self.answers_by_fallback(module, call.callee, fallback) {
            return Some(
                self.reached_from(call, module)
                    .map_or_else(|| self.resolve_by_name(call), Ok),
            );
        }
        let by_name = self.resolve_by_name(call);
        let is_guessed = miss != Miss::ExternalImport
            && self.imports_of(module, None, call.callee).name_an_item();
        Some(match by_name {
            Ok((at, _)) if is_guessed && self.is_in_no_body(at) => {
                Ok((at, confidence::FIRST_PARTY))
            }
            _ => by_name.and(Err(Miss::NotExported)),
        })
    }

    /// The function or the method of the callee's name that code of `module` may give the name without spelling it, as
    /// `choice = _inst.choice` does: one that the name alone binds and the imports of the module reach, else the one
    /// at the top level of a file the module imports itself.
    fn reached_from(&self, call: &Call, module: u32) -> Option<Bound> {
        let by_name = self.resolve_by_name(call).ok();
        if let Some(bound) = by_name.filter(|&(at, _)| self.is_an_attribute_of(module, at)) {
            return Some(bound);
        }
        let includes = self.includes(module);
        let mut defined = (includes.iter())
            .filter_map(|&file| self.top_level_target(call, (file, call.callee)))
            .filter(|&at| !is_value(self.graph.sym(at).kind));
        let at = defined.next()?;
        (defined.next().is_none()).then_some((at, confidence::UNIQUE))
    }

    /// The definition of `name` at the top level of `file` that `call` binds, a value only where no other has the name.
    fn top_level_target(&self, call: &Call, (file, name): (u32, Str)) -> Option<SymbolAt> {
        let defined = self.graph.in_file(self.named(name), file);
        self.call_targets(call, defined.iter().copied())
            .filter(|&at| self.is_in_no_body(at))
            .min_by_key(|&at| is_value(self.graph.sym(at).kind))
    }

    // constraint: a class nested in another records no owner, so its qualified name alone shows the one around it
    fn is_in_no_body(&self, at: SymbolAt) -> bool {
        let around = (self.graph.qualifier(at)).and_then(|scope| {
            self.graph
                .strings
                .get(scope.trim_end_matches(QUALIFIER_SEPARATORS))
        });
        self.graph.sym(at).owner.is_none()
            && self.holder(at).is_none()
            && !around.is_some_and(|around| self.qualified_as(around).any(|it| it.file == at.file))
    }

    // constraint: `m.x` is `m.__dict__["x"]` (cpython `Doc/reference/datamodel.rst:926-927`), and only what runs in the
    // module or is imported into it puts a name there, so a definition of a file the module reaches through no import
    // is none of its attributes, and neither is a method, unless a value of its file may hold it,
    // `choice = _inst.choice`; the graph keeps no list of the names an include brings in, so a definition the module
    // reaches counts as one
    fn is_an_attribute_of(&self, module: u32, at: SymbolAt) -> bool {
        self.reaches(module, at.file)
            && (self.is_in_no_body(at) || self.holds_a_value(at.file, self.graph.sym(at).name))
    }

    /// Whether `file` gives `name` a value at its top level.
    fn holds_a_value(&self, file: u32, name: Str) -> bool {
        let named = self.graph.in_file(self.named(name), file);
        (named.iter()).any(|&at| self.is_in_no_body(at) && is_value(self.graph.sym(at).kind))
    }

    fn answers_by_fallback(&self, module: u32, name: Str, fallback: &str) -> bool {
        let is_open = |fallback: Str| {
            (self.graph.in_file(self.named(fallback), module).iter())
                .any(|&at| self.is_in_no_body(at))
                || self.binding(module, fallback).is_some()
        };
        let is_held = self.holds_a_value(module, name)
            || !self.imports_of(module, None, name).bound.is_empty();
        !is_held && self.graph.strings.get(fallback).is_some_and(is_open)
    }

    fn through_declared_module(&self, call: &Call, qualifier: Str) -> Option<Result<Bound, Miss>> {
        if let Some(module) = self.declared_module(call.file, qualifier) {
            return Some(self.module_definition(call, module));
        }
        self.names_no_symbol(call, qualifier)
            .then_some(Err(Miss::ExternalImport))
    }

    // constraint: daslang reads `mod::f` through `mod` and what it requires publicly, and a module whose definitions
    // the graph holds is a symbol, so a qualifier no symbol holds, whoever's `require` reached it, leaves the graph; a
    // member call's receiver is a value, which no symbol need hold
    fn names_no_symbol(&self, call: &Call, qualifier: Str) -> bool {
        self.reads_modules() && !call.calls_a_method && self.named(qualifier).is_empty()
    }

    fn module_definition(&self, call: &Call, module: u32) -> Result<Bound, Miss> {
        let defined = self.graph.in_file(self.named(call.callee), module);
        self.pick(Pick::FreeTarget(call), defined.iter().copied())
            .map(|at| (at, confidence::IMPORT))
            .ok_or(Miss::NotExported)
    }

    // constraint: the name an import binds holds what the import names, so a namesake elsewhere is a guess where the
    // graph cannot tell what that is
    /// What a bare `call` binds where an import of its file names its callee.
    fn imported_name(&self, call: &Call) -> Option<Result<Bound, Miss>> {
        let bound = self.imported_module_export(call)?;
        Some(match bound {
            Ok(_) | Err(Miss::ExternalImport) => bound,
            Err(_) => {
                (self.resolve_by_name(call)).map(|bound| Self::guessed_past(call.file, bound))
            }
        })
    }

    /// `bound` as a guess where another file than `file` holds it.
    fn guessed_past(file: u32, (at, tier): Bound) -> Bound {
        if at.file == file {
            (at, tier)
        } else {
            (at, tier.min(confidence::FIRST_PARTY))
        }
    }

    // constraint: a bare call names an import only where its file imports a module's file, which no Go import does, so
    // the calls of a file without one ask nothing of its bindings
    /// What the import that names the callee of a bare `call` binds it to; `None` where none does, or where the tiers
    /// below answer it as well: under [`ModuleMembers::Anywhere`] an import that reaches no definition, and an import
    /// of code outside the graph beside a definition of the caller's own file.
    fn imported_module_export(&self, call: &Call) -> Option<Result<Bound, Miss>> {
        if !self.graph.has_bindings(call.file) {
            return None;
        }
        if self.modules_are_namespaces() {
            let imports = self.imports_of(call.file, Some(call.caller_at()), call.callee);
            if !imports.in_a_body && !imports.name_an_item() {
                return None;
            }
            return Some(self.one_import(call, (call.file, &imports), &mut Vec::new()));
        }
        let bindings = self.bindings(call.file);
        if !bindings.modules {
            return None;
        }
        let &NamedImport { target, source, .. } =
            (bindings.named.iter()).find(|import| import.name == call.callee)?;
        // constraint: a definition that a body or a namespace around the call declares hides the import
        let callee = self.graph.strings.resolve(call.callee);
        let own = (self
            .graph
            .in_file(self.named(call.callee), call.file)
            .iter())
        .copied();
        let hiding = (self.call_targets(call, own))
            .filter_map(|at| Some((self.shared_scope(call.caller_at(), at, callee)?.index, at)))
            .max_by_key(|&(scope, _)| scope);
        if let Some((_, at)) = hiding {
            return Some(Ok((at, confidence::SAME_FILE)));
        }
        let module = self.graph.slot_of(target?)?;
        (self
            .module_item(call, (module, source), &mut Vec::new())
            .ok())
        .map(Ok)
    }

    // constraint: which arm of a `try` or an `if` runs no syntax shows, so several imports of a name in one scope name
    // a definition surely only where each leads to it, and code outside the graph only where each leads there; the
    // first definition beside another, beside code outside the graph, as a C accelerator, or beside a name that cannot
    // be followed is a guess
    /// What `imports`, which `importer` holds, all bind their name to.
    fn one_import(
        &self,
        call: &Call,
        (importer, imports): (u32, &Imports),
        visited: &mut Vec<(u32, Str)>,
    ) -> Result<Bound, Miss> {
        let depth = visited.len();
        let mut one = None;
        for &Import { module, item } in &imports.bound {
            visited.truncate(depth);
            let reached = match (module.map(|module| self.graph.slot_of(module)), item) {
                (None, _) => Err(Miss::ExternalImport),
                (Some(Some(module)), Some(name)) => {
                    (self.module_item(call, (module, name), visited))
                        .map(|(at, tier)| (at, tier.min(self.import_tier(importer, module))))
                }
                _ => Err(Miss::NotExported),
            };
            one = Some(match (one, reached) {
                (None, _) | (Some(Err(Miss::ExternalImport)), Err(Miss::ExternalImport)) => reached,
                (Some(Ok((other, held))), Ok((at, tier))) if other == at => {
                    Ok((at, tier.min(held)))
                }
                (Some(Ok((at, _))), _) | (Some(Err(_)), Ok((at, _))) => {
                    Ok((at, confidence::FIRST_PARTY))
                }
                _ => Err(Miss::NotExported),
            });
        }
        one.unwrap_or(Err(Miss::NotExported))
    }

    // constraint: `sys.path`, which no file shows, decides whether an import reads a module no directory around the
    // importing file holds, and the resolver includes no such module
    /// The tier an import of `importer` that names the module `module` binds at, at most.
    fn import_tier(&self, importer: u32, module: u32) -> u8 {
        if self.modules_are_namespaces() && !self.includes(importer).contains(&module) {
            confidence::UNIQUE
        } else {
            confidence::IMPORT
        }
    }

    fn default_import(&self, call: &Call) -> Option<u32> {
        if self.graph.file(call.file).bindings.is_empty() {
            return None;
        }
        (self.bindings(call.file).defaults.iter())
            .find(|&&(held, _)| held == call.callee)
            .map(|&(_, module)| module)
    }

    // constraint: a default import binds what its module exports as `default`, which the extraction names `default`
    // where it is a function or a class with no name of its own, and a re-export of the name where it has one; a
    // default export of an expression, `export default wrap(widget)`, is read where the import spells the name of a
    // top-level value of the module; nothing else the graph holds is what the import binds
    fn default_export(&self, call: &Call, module: u32) -> Result<Bound, Miss> {
        let default = self.graph.strings.get(ImportBinding::DEFAULT_EXPORT);
        if let Some(bound) =
            default.and_then(|default| self.target_of_a_module(call, (module, default, "")))
        {
            return Ok(bound);
        }
        let defined = self
            .graph
            .in_file(self.named(call.callee), module)
            .iter()
            .copied();
        self.call_targets(call, defined)
            .find(|&at| self.is_a_value_of_its_module(at))
            .map(|at| (at, confidence::INCLUDE))
            .ok_or(Miss::NotExported)
    }

    // constraint: a call names a value, which a type alias or an interface is not (TypeScript 7.0.2
    // `src/compiler/diagnosticMessages.json:3312`), and a member of an object type records no owner
    /// Whether a module may export `at` as a value that a call names.
    fn is_a_value_of_its_module(&self, at: SymbolAt) -> bool {
        self.declared_at_top_level(at)
            && !matches!(
                self.graph.sym(at).kind,
                SymbolKind::TypeAlias
                    | SymbolKind::Interface
                    | SymbolKind::Method
                    | SymbolKind::Field
            )
    }

    fn module_export(&self, call: &Call, module: u32) -> Result<Bound, Miss> {
        self.module_item(call, (module, call.callee), &mut Vec::new())
    }

    // constraint: a module's file can hold what its module exports through a re-export, a macro or an inline module
    // its definitions do not show, so a name it does not define at its top level goes on to the module's `use`s and
    // globs, to a macro that a file below exports and then to the tiers below; a type shares its name with a function
    // only where the language keeps types apart from values, as Rust's `struct kevent` beside the `extern` function
    // `kevent`, so the call names the function; no path reaches a macro the file does not export, and a call from the
    // module or a module below it, the files its file includes, sees its other private definitions too; a test
    // definition is compiled into its crate's test build alone, where the crate's test code sees it through a path, so
    // test code that shares an include root with the file sees it from any module, and other code from none; a language
    // without crates runs a test definition wherever an import names it, and an ECMAScript module shows what it exports
    // alone
    fn module_item(
        &self,
        call: &Call,
        (module, name): (u32, Str),
        visited: &mut Vec<(u32, Str)>,
    ) -> Result<Bound, Miss> {
        if self.modules_are_namespaces() {
            return self.attribute(call, (module, name), visited);
        }
        if self.reads_types_through_imports() {
            return self
                .target_of_a_module(call, (module, name, ""))
                .ok_or(Miss::NotExported);
        }
        let defined = self.graph.in_file(self.named(name), module);
        let has_crates = self.conventions.member_calls == MemberCalls::ModulePaths;
        let tests_seen = self.graph.flags(call.caller_at()).is_test();
        let in_one_crate = OnceCell::new();
        let in_one_crate =
            || *in_one_crate.get_or_init(|| self.share_an_include_root(call.file, module));
        let answers = self
            .call_targets(call, defined.iter().copied())
            .filter(|&at| {
                let symbol = self.graph.sym(at);
                self.declared_at_top_level(at)
                    && (!has_crates
                        || !self.graph.flags(at).is_test()
                        || (tests_seen && in_one_crate()))
                    && (symbol.exported() || symbol.kind != SymbolKind::Macro)
            });
        let Some(at) = answers.min_by_key(|&at| self.graph.sym(at).kind.is_type()) else {
            return self.used_by_module(call, (module, name), visited);
        };
        let is_seen = self.graph.sym(at).exported() || self.is_within_module(call.file, module);
        is_seen
            .then_some((at, confidence::IMPORT))
            .ok_or(Miss::NotExported)
    }

    // constraint: a module's namespace holds what its code bound last (`Doc/reference/datamodel.rst` of cpython,
    // Modules), a test definition and one with an underscore among them, and the resolver binds a name to an item only
    // where no definition of the file holds the name
    /// The attribute `name` of the module `module`, under [`ModuleMembers::Reached`].
    fn attribute(
        &self,
        call: &Call,
        (module, name): (u32, Str),
        visited: &mut Vec<(u32, Str)>,
    ) -> Result<Bound, Miss> {
        let own = (self.top_level_target(call, (module, name))).map(|at| (at, confidence::IMPORT));
        match own {
            Some(own) if !self.imports_of(module, None, name).name_an_item() => Ok(own),
            _ => {
                (self.used_by_module(call, (module, name), visited)).or_else(|miss| own.ok_or(miss))
            }
        }
    }

    // constraint: a Rust module answers a name it does not define through its `use` of the name, read whether written
    // `pub use` or not, since code that compiles reaches no private `use` from outside the module; else through its
    // globs, which its own names shadow, one answer among them; a macro invocation that neither answers goes on to a
    // macro a file below exports, since a `use` of a function brings no macro of its name; each module is read once
    // under each name, so a chain or a cycle of re-exports ends
    fn used_by_module(
        &self,
        call: &Call,
        (module, name): (u32, Str),
        visited: &mut Vec<(u32, Str)>,
    ) -> Result<Bound, Miss> {
        if visited.contains(&(module, name)) {
            return Err(Miss::NotExported);
        }
        visited.push((module, name));
        let imports = self.imports_of(module, None, name);
        let reached = if imports.bound.is_empty() {
            self.globbed_by_module(call, (module, name), visited)
        } else {
            self.one_import(call, (module, &imports), visited)
        };
        reached.or_else(|miss| (self.macro_exported_below(call, (module, name))).ok_or(miss))
    }

    // constraint: a glob of a module's file, a Rust one or a Python wildcard import, binds what that file shows the
    // call as a named import of it does, below the file's own definitions, which shadow a glob's; two globs that answer
    // with one item bring that item (rust-reference `src/names/name-resolution.md:195`), and two that differ bring
    // none; a Python one leaves out a name with an underscore, or each its module's `__all__` does not list, which the
    // graph does not read (`import_all_from`, `Python/intrinsics.c:38-100` of cpython), so it is less sure than a named
    // one
    /// The item `name` that the globs of the file `module` bring.
    fn globbed_by_module(
        &self,
        call: &Call,
        (module, name): (u32, Str),
        visited: &mut Vec<(u32, Str)>,
    ) -> Result<Bound, Miss> {
        let is_public = !self.graph.strings.resolve(name).starts_with('_');
        let most = match self.conventions.module_members {
            ModuleMembers::Reached(_) if !is_public => return Err(Miss::NotExported),
            ModuleMembers::Reached(_) => confidence::INCLUDE,
            _ => confidence::IMPORT,
        };
        let mut one = Err(Miss::NotExported);
        for &target in &self.bindings(module).dot_dirs {
            let Some(target) = self.graph.slot_of(target) else {
                continue;
            };
            match (self.module_item(call, (target, name), visited), one) {
                (Ok((at, _)), Ok((other, _))) if at != other => return Err(Miss::NotExported),
                (Ok((at, tier)), _) => one = Ok((at, tier.min(most))),
                (Err(Miss::ExternalImport), Err(_)) => one = Err(Miss::ExternalImport),
                (Err(_), _) => {}
            }
        }
        one
    }

    fn is_within_module(&self, file: u32, module: u32) -> bool {
        file == module || self.reaches(module, file)
    }

    fn share_an_include_root(&self, file: u32, other: u32) -> bool {
        let roots = self.include_roots(other);
        self.include_roots(file)
            .iter()
            .any(|root| roots.binary_search(root).is_ok())
    }

    // constraint: a Rust crate is the files its root, which no file includes, includes directly or through others
    fn include_roots(&self, file: u32) -> Rc<[u32]> {
        derived(&self.roots, file, || self.walk_to_roots(file).into())
    }

    fn walk_to_roots(&self, file: u32) -> Vec<u32> {
        let mut visited: HashSet<u32, FixedState> = HashSet::default();
        visited.insert(file);
        let mut pending = vec![file];
        let mut roots = Vec::new();
        while let Some(current) = pending.pop() {
            let mut includers = self.graph.includers_of(current).peekable();
            if includers.peek().is_none() {
                roots.push(current);
            }
            pending.extend(includers.filter(|&includer| visited.insert(includer)));
        }
        roots.sort_unstable();
        roots
    }

    fn at_top_level(&self, at: SymbolAt) -> bool {
        self.declared_at_top_level(at) && !self.graph.flags(at).is_test()
    }

    fn declared_at_top_level(&self, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        symbol.owner.is_none() && symbol.qualified_name == symbol.name && self.holder(at).is_none()
    }

    // constraint: Rust's `#[macro_export]` places a macro at its crate's root whatever module defines it, so a macro
    // invocation of a name the module answers in no other way binds the one exported macro of the name that a file it
    // includes, directly or through others, defines; two leave the call to the tiers below
    fn macro_exported_below(&self, call: &Call, (module, name): (u32, Str)) -> Option<Bound> {
        if !self.is_of_the_call_s_form(call, SymbolKind::Macro) {
            return None;
        }
        let closure = OnceCell::new();
        let mut exported = self.named(name).iter().copied().filter(|&at| {
            let symbol = self.graph.sym(at);
            symbol.kind == SymbolKind::Macro
                && symbol.exported()
                && at.file != module
                && self.at_top_level(at)
                && closure
                    .get_or_init(|| self.closure(module))
                    .binary_search(&at.file)
                    .is_ok()
        });
        let at = exported.next()?;
        exported
            .next()
            .is_none()
            .then_some((at, confidence::IMPORT))
    }

    pub(crate) fn unadmitted(&self, call: &Call) -> Miss {
        if self.named(call.callee).is_empty() && self.qualified(call.callee).is_none() {
            Miss::Undefined
        } else {
            Miss::NotAdmitted
        }
    }

    fn imported(
        &self,
        candidates: &Candidates<'_>,
        (importer, target): (u32, Option<Str>),
        pick: Pick<'_>,
    ) -> Option<Bound> {
        let dir = target?;
        let declared = if self.is_external_test_of(importer, dir) {
            self.in_tested_package(candidates, importer)
        } else {
            self.declared_in(candidates, dir)
        };
        let at = self.pick(pick, declared.into_iter())?;
        self.graph
            .sym(at)
            .exported()
            .then_some((at, confidence::IMPORT))
    }

    // constraint: the go command compiles a package's test files into the package an external test package of the same
    // directory imports, so such an import sees what a test file of the package declares, most often `export_test.go`
    fn is_external_test_of(&self, importer: u32, dir: Str) -> bool {
        let file = self.graph.file(importer);
        self.conventions.directory_packages
            && file.dir == dir
            && file
                .symbols
                .first()
                .is_some_and(|symbol| symbol.flags.is_test())
    }

    fn in_tested_package(&self, candidates: &Candidates<'_>, importer: u32) -> Vec<SymbolAt> {
        let file = self.graph.file(importer);
        candidates
            .in_dir(self.graph, file.dir)
            .iter()
            .copied()
            .filter(|&at| {
                self.graph.file(at.file).package != file.package && self.holder(at).is_none()
            })
            .collect()
    }

    fn dot_imported(
        &self,
        candidates: &Candidates<'_>,
        file: u32,
        pick: Pick<'_>,
    ) -> Option<SymbolAt> {
        let mut unique = None;
        for &dir in &self.bindings(file).dot_dirs {
            let Some(at) = self
                .pick(pick, self.declared_in(candidates, dir).into_iter())
                .filter(|&at| self.graph.sym(at).exported())
            else {
                continue;
            };
            if unique.is_some() {
                return None;
            }
            unique = Some(at);
        }
        unique
    }

    // constraint: the name binds only where one target is unique among every directly included file, so a file that
    // offers several makes the tier abstain as two files that offer one each do
    fn included(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        reach: Option<&Reach>,
    ) -> Option<SymbolAt> {
        match self.imported_function(call, candidates, reach) {
            Scoped::One(at) => return Some(at),
            Scoped::Several => return None,
            Scoped::Nothing => {}
        }
        let includes = self.includes(call.file);
        let defined_directly = includes
            .iter()
            .map(|&included| candidates.in_file(self.graph, included));
        match self.offered(call, reach, defined_directly) {
            Scoped::One(at) => Some(at),
            Scoped::Several => None,
            Scoped::Nothing => self.through_includes(call, candidates, reach),
        }
    }

    // constraint: an import names a function of a package, whichever file of the tree holds it, and the functions that
    // imports name come first, then those of the caller's own package, then those of a package imported whole, Kotlin
    // specification `overload-resolution.md`:316-320
    /// The function that the imports of a bare `call`'s file bring in, as [`Self::imports_function`] says, or the class
    /// that one of them names, where one file of the nearest module offers it, as [`Self::of_the_nearest_module`] says.
    fn imported_function(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        reach: Option<&Reach>,
    ) -> Scoped {
        if call.receiver.is_some()
            || !matches!(self.conventions.free_functions, FreeFunctions::Imported(_))
        {
            return Scoped::Nothing;
        }
        let kind = |at: SymbolAt| self.graph.sym(at).kind;
        let is_visible = |at: SymbolAt| {
            !self.is_private(at) && !self.is_kept_from(call, at) && self.can_bind_by_name(call, at)
        };
        // constraint: an import names a class and a function of one name at once, and both are callables of one set,
        // Kotlin specification `packages.md`:32-34 and `overload-resolution.md`:316-320
        let may_run = |at: SymbolAt, by_name: bool| match kind(at) {
            SymbolKind::Function => by_name || self.imports_function(call.file, at) == Some(true),
            SymbolKind::TypeAlias => by_name,
            _ => by_name && self.may_construct(call, at),
        };
        let offered = |by_name: bool| {
            let mut imported: Vec<SymbolAt> = (candidates.targets.iter().copied())
                .filter(|&at| {
                    self.imports_a_member(call.file, at) == by_name
                        && may_run(at, by_name)
                        && is_visible(at)
                })
                .collect();
            // constraint: the constructors an alias gives are those of a class the graph may not hold, and a function
            // named as the alias is most often declared for the calls that no such constructor takes
            if (imported.iter()).any(|&at| kind(at) == SymbolKind::Function) {
                imported.retain(|&at| kind(at) != SymbolKind::TypeAlias);
            }
            let nearest = self.of_the_nearest_module(call.file, imported);
            self.offered(
                call,
                reach,
                nearest.chunk_by(|left, right| left.file == right.file),
            )
        };
        let named = offered(true);
        let package = self.graph.file(call.file).package;
        let is_of_the_package = |&at: &SymbolAt| {
            kind(at) == SymbolKind::Function
                && self.graph.file(at.file).package == package
                && is_visible(at)
        };
        if named != Scoped::Nothing || candidates.targets.iter().any(is_of_the_package) {
            return named;
        }
        offered(false)
    }

    // constraint: no path tells the module of a file, and modules that declare one package do not see each other unless
    // one depends on the other. A file includes the files of a package it imports under its own source root, and those
    // of the types it imports, which most often declare the extensions it imports with them, `flatMap` with `Either`;
    // past these, the directories that a file shares with the caller's are the nearest sign of its module
    /// Of `offered`, functions of one name that `file` sees alike, those in the files it includes, where it includes
    /// one, and of these those in the files that share the most directories with it; of functions of several packages,
    /// all that the first rule leaves, since no nearness tells which package a call means.
    pub(crate) fn of_the_nearest_module(
        &self,
        file: u32,
        mut offered: Vec<SymbolAt>,
    ) -> Vec<SymbolAt> {
        if offered.iter().all(|at| at.file == offered[0].file) {
            return offered;
        }
        let includes = self.includes(file);
        let is_included = |at: &SymbolAt| includes.contains(&at.file);
        if offered.iter().any(is_included) {
            offered.retain(is_included);
        }
        let package = |at: &SymbolAt| self.graph.file(at.file).package;
        if offered.iter().any(|at| package(at) != package(&offered[0])) {
            return offered;
        }
        self.graph.nearest(file, offered)
    }

    // constraint: past the direct includes a name binds only where few definitions share it and one file of those the
    // includes reach offers it, as a common name's one definition there is most often a namesake of code outside the
    // graph; a member call takes a member alone there, since a free function offered to it is a member read as free
    fn through_includes(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
        reach: Option<&Reach>,
    ) -> Option<SymbolAt> {
        if self.conventions.include_reach == IncludeReach::Direct {
            return None;
        }
        let named_receiver = call
            .receiver
            .is_some_and(|receiver| !self.graph.strings.resolve(receiver).is_empty());
        let named = candidates.named;
        if named_receiver || named.len() > THROUGH_INCLUDES_MAX_DEFINITIONS {
            return None;
        }
        let closure = self.closure(call.file);
        let defined_further_in = named
            .chunk_by(|left, right| left.file == right.file)
            .filter(|defined| {
                defined[0].file != call.file && closure.binary_search(&defined[0].file).is_ok()
            });
        match self.offered(call, reach, defined_further_in) {
            Scoped::One(at) if call.receiver.is_none() || self.graph.sym(at).owner.is_some() => {
                Some(at).filter(|&at| !self.game_keeps_another_copy(call, named, at))
            }
            Scoped::One(_) | Scoped::Nothing | Scoped::Several => None,
        }
    }

    // constraint: an include of a shared file resolves to the copy nearest that file, not to the copy of the game that
    // compiles it, so past the direct includes a reached macro is another game's where a copy sits nearer the call
    fn game_keeps_another_copy(&self, call: &Call, named: &[SymbolAt], reached: SymbolAt) -> bool {
        self.conventions.include_reach == IncludeReach::Script
            && self
                .nearest_copy(call.file, self.call_targets(call, named.iter().copied()))
                .is_some_and(|nearest| nearest != reached)
    }

    fn offered<'a>(
        &self,
        call: &Call,
        reach: Option<&Reach>,
        defined_per_file: impl Iterator<Item = &'a [SymbolAt]>,
    ) -> Scoped {
        let rule = self.conventions.included_runtime_members;
        let narrowed = |at: SymbolAt| match rule {
            IncludedRuntimeMembers::SpelledOrOwn => call.names_a_runtime_method,
            IncludedRuntimeMembers::SpelledOwnOrExported => {
                call.names_a_runtime_method
                    || (call.calls_a_method && !self.graph.sym(at).exported())
            }
            _ => false,
        };
        let kept = |at: SymbolAt| !narrowed(at) || self.spelled_or_own(call, at);
        let turns_away = rule == IncludedRuntimeMembers::SpelledOwnOrExported;
        let mut turned_away = false;
        let mut unique = Scoped::Nothing;
        for defined in defined_per_file.filter(|defined| !defined.is_empty()) {
            let offered = (defined.iter().copied())
                .filter(|&at| self.imports_function(call.file, at) != Some(false));
            match self.scoped(call, offered.filter(|&at| turns_away || kept(at)), reach) {
                Scoped::One(at) if !kept(at) => turned_away = true,
                Scoped::Nothing => {}
                Scoped::One(at) if unique == Scoped::Nothing => unique = Scoped::One(at),
                Scoped::One(_) | Scoped::Several => return Scoped::Several,
            }
        }
        match unique {
            Scoped::One(_) if turned_away => Scoped::Several,
            unique => unique,
        }
    }

    /// Whether `at` is no member, or a member whose owner the call's receiver spells, the caller's own owner is or
    /// derives from, or is an interface or a type alias.
    fn spelled_or_own(&self, call: &Call, at: SymbolAt) -> bool {
        let Some(owner) = self.graph.sym(at).owner else {
            return true;
        };
        self.receiver_spells_owner(call, at)
            || self
                .graph
                .sym(call.caller_at())
                .owner
                .is_some_and(|own| self.owner_derives_from(own, owner))
            || self.qualified(owner).is_some_and(|ty| {
                matches!(
                    self.graph.sym(ty).kind,
                    SymbolKind::Interface | SymbolKind::TypeAlias
                )
            })
    }

    /// Whether `member`, which an included file offers `call`, answers it only as a guess under
    /// [`IncludedRuntimeMembers::SpelledOwnOrGuessed`].
    fn guesses_the_included_member(
        &self,
        call: &Call,
        member: SymbolAt,
        candidates: &Candidates<'_>,
    ) -> bool {
        let is_shared = || {
            let name = self.graph.sym(member).qualified_name;
            (candidates.targets.iter()).any(|&at| self.graph.sym(at).qualified_name != name)
        };
        // constraint: a value has no function outside every owner as its method, only a module has, and an import binds
        // a module's name; a dotted module's path is recorded as the empty receiver, as an unnamed value is, so a call
        // on that one keeps the function, and a class nested in another records no owner, so a class is kept too
        let is_no_method_of_the_value = || {
            let symbol = self.graph.sym(member);
            symbol.owner.is_none()
                && !symbol.kind.is_type()
                && (self.named_receiver(call))
                    .is_some_and(|receiver| self.binding(call.file, receiver).is_none())
        };
        self.conventions.included_runtime_members == IncludedRuntimeMembers::SpelledOwnOrGuessed
            && (call.names_a_runtime_method || is_shared())
            && (is_no_method_of_the_value() || !self.spelled_or_own(call, member))
    }

    // constraint: a daslang call picks its overload by argument types the graph does not read, and what a public
    // `require` brings overloads the names of every file, `empty` and `string` first, so it reaches no call
    fn re_exported(&self, call: &Call) -> Option<SymbolAt> {
        if self.conventions.value_uses == ValueUses::Expanded {
            return None;
        }
        let mut walk = ReExportWalk {
            cascade: self,
            pick: Pick::FreeTarget(call),
            visited: HashSet::default(),
        };
        self.includes(call.file)
            .iter()
            .find_map(|&included| walk.follow(included, call.callee))
    }

    // constraint: a qualified call finds only the declarations that precede it in its translation unit (C++ draft
    // `source/basic.tex:1743`, [basic.lookup.general]), and a specialization serves only a use its declaration is
    // reachable from (`source/templates.tex:7451`, [temp.expl.spec]), so a definition in `std` the caller's file does
    // not reach is not the callee, which is the standard library the build compiles against; the gate stays on the
    // library namespace, since an include the graph does not resolve hides other names' headers
    // constraint: a program adds to `std` only a specialization that depends on a type of its own
    // (`source/lib-intro.tex:3012` and :3019, [namespace.std]), so a definition there that depends on none
    // redeclares a name of the library, or stands in for it where a library lacks it, and the call means the
    // library's own
    /// Whether `call` can mean `at`: `at` is outside the language's library namespace, or in a file the caller's file
    /// reaches and of the program's own, a class specialization or a function with a parameter of a type the graph
    /// holds outside that namespace.
    fn can_mean(&self, call: &Call, at: SymbolAt) -> bool {
        let symbol = self.graph.sym(at);
        if (self.in_the_library(self.graph.strings.resolve(symbol.qualified_name))).is_none() {
            return true;
        }
        if !self.reaches(call.file, at.file) {
            return false;
        }
        if derives(symbol.kind) {
            return symbol.signature.is_some_and(|head| {
                let strings = &self.graph.strings;
                heads_a_specialization(strings.resolve(head), strings.resolve(symbol.name))
            });
        }
        let types = (symbol.kind == SymbolKind::Function)
            .then(|| self.graph.file(at.file).parameter_types(at.index))
            .flatten();
        let parameters =
            types.and_then(|types| parse_parameters(self.graph.strings.resolve(types)));
        parameters.is_some_and(|parameters| {
            parameters.iter().any(|&(parameter, _)| {
                matches!(parameter, Parameter::Named(written) if self.names_a_program_type(written))
            }) && self.may_take_scalar_arguments(call, &parameters)
        })
    }

    // constraint: a qualified name is looked up in the class or namespace its scope nominates (C++ draft
    // `source/basic.tex:2461`, [basic.lookup.qual.general]), so a member or a nested type written through `std` and a
    // class is one of a class in `std`, never of a namesake class in another namespace
    /// `bound`, a member or a nested type, where `call`'s callee is written outside the language's library namespace,
    /// or the class that holds it is in that namespace and one `call` can mean; else [`Miss::Undefined`].
    fn as_the_library_s(&self, call: &Call, bound: Bound) -> Result<Bound, Miss> {
        let outside = (self.in_the_library(self.graph.strings.resolve(call.callee))).is_none();
        (outside
            || self
                .class_of(bound.0)
                .is_some_and(|class| self.the_library_holds(call, class)))
        .then_some(bound)
        .ok_or(Miss::Undefined)
    }

    /// Whether `class` is in the language's library namespace and one `call` can mean.
    pub(crate) fn the_library_holds(&self, call: &Call, class: SymbolAt) -> bool {
        let qualified = self
            .graph
            .strings
            .resolve(self.graph.sym(class).qualified_name);
        self.in_the_library(qualified).is_some() && self.can_mean(call, class)
    }

    /// Whether `call` is the construction an object declaration records, its class's bare name on a receiver that
    /// spells the class through the language's library namespace, `string` on `std::string`.
    fn constructs_through_the_library(&self, call: &Call) -> bool {
        self.named_receiver(call).is_some_and(|receiver| {
            (self.in_the_library(self.graph.strings.resolve(receiver))).is_some()
                && self.bare_owner(receiver) == Some(call.callee)
        })
    }

    // constraint: a type written with a nested-name-specifier is looked up only in the scope it nominates, in a
    // namespace with the namespaces its using-directives nominate (clang `lib/Sema/SemaDecl.cpp:332` and `:394`,
    // `Sema::getTypeName`; C++ draft `source/basic.tex:2612`, [namespace.qual]), and a declaration runs a constructor
    // of the class found (clang `lib/Sema/SemaInit.cpp:4555`), so an object declared through `std` constructs a class
    // of `std`; an explicit specialization serves only the arguments its head names (C++ draft
    // `source/templates.tex:7275`, [temp.expl.spec])
    /// The candidates of `call` that are a class the library namespace holds, `call` can mean and its receiver's
    /// template arguments do not set apart as an explicit specialization of other arguments, or a member of one;
    /// [`Miss::Undefined`] where none is.
    fn the_library_s<'c>(
        &self,
        call: &Call,
        candidates: &Candidates<'c>,
    ) -> Result<Candidates<'c>, Miss> {
        let written =
            (self.named_receiver(call)).map_or("", |receiver| self.graph.strings.resolve(receiver));
        let constructed = |class: SymbolAt| {
            self.the_library_holds(call, class) && !self.names_no_class_held(written, &[class])
        };
        let targets: Vec<SymbolAt> = (candidates.targets.iter().copied())
            .filter(|&at| {
                if self.graph.sym(at).kind.is_type() {
                    constructed(at)
                } else {
                    self.class_of(at).is_some_and(constructed)
                }
            })
            .collect();
        if targets.is_empty() {
            return Err(Miss::Undefined);
        }
        Ok(Candidates::scanned(
            candidates.named,
            targets,
            candidates.turned_away,
        ))
    }

    /// What `call`, a construction through the library namespace, binds among [`Self::the_library_s`] candidates: the
    /// constructor of the class its receiver names, else the class its receiver's template arguments pick.
    fn construction_in_the_library(
        &self,
        call: &Call,
        candidates: &Candidates<'_>,
    ) -> Result<Bound, Miss> {
        let of_the_library = self.the_library_s(call, candidates)?;
        match self.member_of_a_reached_owner(call, &of_the_library) {
            OwnerMember::Member(at) => return Ok((at, confidence::RECEIVER)),
            OwnerMember::Ambiguous => return Err(Miss::Ambiguous),
            OwnerMember::Elsewhere | OwnerMember::NotDeclared | OwnerMember::Outside => {}
        }
        let classes = kept(&of_the_library.targets, |&at| {
            self.graph.sym(at).kind.is_type()
        });
        let tier = self.reached_tier(call.file, &classes);
        let tier = self.with_specializations(call.file, tier, &classes);
        let written =
            (self.named_receiver(call)).map_or("", |receiver| self.graph.strings.resolve(receiver));
        (self.picked_by_arguments(written, &tier))
            .map(|at| (at, confidence::RECEIVER))
            .ok_or(Miss::Undefined)
    }

    /// What `written` names inside the language's library namespace, `string` of `std::string` or `::std::string`;
    /// `None` where it spells no name through that namespace.
    pub(crate) fn in_the_library<'w>(&self, written: &'w str) -> Option<&'w str> {
        let library = self.conventions.library_namespace?;
        let separator = self.conventions.scope_separator.unwrap_or("::");
        (written.trim_start_matches(separator).strip_prefix(library))?.strip_prefix(separator)
    }

    // constraint: a name written relative to its scope inside `std` finds the namespace's own type of that name before
    // an outer one (C++ draft `source/basic.tex:2027`, [basic.lookup.unqual])
    /// Whether `written` spells no name through the library namespace, and the graph holds a type outside that
    /// namespace of the name it spells: of that whole qualified name where it is written from the global namespace,
    /// else of its last name, where the library namespace holds no type of the name as written.
    fn names_a_program_type(&self, written: &str) -> bool {
        if self.in_the_library(written).is_some() {
            return false;
        }
        let separator = self.conventions.scope_separator.unwrap_or("::");
        if let Some(rooted) = written.strip_prefix(separator) {
            return self.graph.strings.get(rooted).is_some_and(|qualified| {
                self.qualified_as(qualified)
                    .any(|at| self.graph.sym(at).kind.is_type())
            });
        }
        let last = written.rsplit(separator).next().unwrap_or(written);
        let named = (self.graph.strings.get(last)).map_or(&[][..], |name| self.named(name));
        let mut held_outside = false;
        for &at in named {
            let symbol = self.graph.sym(at);
            if !symbol.kind.is_type() {
                continue;
            }
            match self.in_the_library(self.graph.strings.resolve(symbol.qualified_name)) {
                Some(name) if name == written => return false,
                Some(_) => {}
                None => held_outside = true,
            }
        }
        held_outside
    }

    /// The last two names a callee spells, `Widget::draw` of `b::Widget::draw`, with the scope written before the
    /// member, `b::Widget`.
    fn trailing_pair(&self, callee: Str) -> Option<(&'g str, Str)> {
        let separator = self.conventions.scope_separator?;
        let written = self.graph.strings.resolve(callee);
        let last = written.rfind(separator)?;
        let previous = written[..last].rfind(separator)?;
        let tail = self
            .graph
            .strings
            .get(&written[previous + separator.len()..])?;
        Some((&written[..last], tail))
    }

    // constraint: a member keeps its class's bare name in its qualified name, so namesake classes in two namespaces
    // share it, and the scope written before the member names the class C++ looks up from the scopes around the call
    // outward; the first in path order stands where that scope names none of them, and where the graph locates no
    // class of the first, as for an out-of-line definition no declaration links to, whose class may be the one named
    // constraint: the C++ extraction records no parameter count for a definition, so of overloads in one class the
    // graph binds the first, which a call of another count does not run
    /// Of the members `tail` qualifies, the one of the class `scope` names, else `first`, at `tier`; where the
    /// callee's scopes are written with template arguments, the one of the class they pick, at the include tier at most
    /// where that class holds another member of the name, else a miss.
    fn member_of_the_written_class(
        &self,
        call: &Call,
        (scope, tail): (&str, Str),
        (first, tier): Bound,
    ) -> Result<Bound, Miss> {
        let caller = call.caller_at();
        let argued = (call.written_callee)
            .and_then(|written| written_scope(self.graph.strings.resolve(written)))
            .filter(|scope| scope.contains('<'));
        let rooted = |scope| match self.conventions.scope_separator {
            Some(separator) if call.written_from_root => Cow::Owned(format!("{separator}{scope}")),
            _ => Cow::Borrowed(scope),
        };
        let mut found = self
            .qualified_as(tail)
            .filter(|&at| self.is_candidate(call, at));
        if let Some(argued) = argued {
            let mut members: Vec<SymbolAt> = found.collect();
            members.sort_by_key(|&at| self.graph.order_of(at));
            let (member, overloaded) =
                self.member_of_the_specialization(call, &rooted(argued), &members)?;
            return Ok((
                member,
                if overloaded {
                    tier.min(confidence::INCLUDE)
                } else {
                    tier
                },
            ));
        }
        let (Some(one), Some(two)) = (found.next(), found.next()) else {
            return Ok((first, tier));
        };
        if self.class_of(first).is_none() {
            return Ok((first, tier));
        }
        let mut members: Vec<SymbolAt> = [one, two].into_iter().chain(found).collect();
        members.sort_by_key(|&at| self.graph.order_of(at));
        Ok((
            self.twin(caller, &rooted(scope), &members)
                .map_or(first, Twin::member),
            tier,
        ))
    }

    // constraint: a class template and its specializations share one qualified name, and a construction written with
    // template arguments constructs the specialization those arguments pick, else the primary template, C++ draft
    // `source/expressions.tex:4222` [expr.type.conv] and `source/templates.tex:3944` [temp.spec.partial.match]
    // constraint: a qualified name's lookup context is the class its preceding scope nominates, C++ draft
    // `source/basic.tex:2461` [basic.lookup.qual.general], so a scope written with template arguments names the
    // specialization they pick
    /// The class of a template and its specializations that the template arguments of `call`'s callee pick, as a
    /// receiver's pick among them, where `at` is one of those classes and the arguments pick one; else `at`, unless it
    /// is an explicit specialization of other arguments. Then [`Miss::Undefined`] where every class of the name is
    /// one, so the class the call constructs is one the graph does not hold, and [`Miss::Ambiguous`] where a primary
    /// template or a partial specialization of the name may take the arguments. Where `at` is a member and the
    /// callee's scopes take arguments, the member of the class those scopes name.
    fn written_specialization(&self, call: &Call, (at, confidence): Bound) -> Result<Bound, Miss> {
        let Some(written) = call.written_callee else {
            return Ok((at, confidence));
        };
        let class = self.graph.sym(at);
        if !derives(class.kind) {
            return match written_scope(self.graph.strings.resolve(written)) {
                Some(scope) if scope.contains('<') => self.member_of_the_written_class(
                    call,
                    (scope, class.qualified_name),
                    (at, confidence),
                ),
                _ => Ok((at, confidence)),
            };
        }
        let tier: Vec<SymbolAt> = (self.qualified_as(class.qualified_name))
            .filter(|&other| derives(self.graph.sym(other).kind) && self.is_candidate(call, other))
            .collect();
        let written = self.graph.strings.resolve(written);
        if tier.len() > 1
            && let Some(picked) = self.picked_by_arguments(written, &tier)
        {
            return Ok((picked, confidence));
        }
        if !self.names_no_class_held(written, &[at]) {
            return Ok((at, confidence));
        }
        Err(if self.names_no_class_held(written, &tier) {
            Miss::Undefined
        } else {
            Miss::Ambiguous
        })
    }

    // constraint: a bare name written with template arguments names the template, inside the template's own body too,
    // C++ draft `source/templates.tex:5258` [temp.local], so the arguments pick there as elsewhere
    /// `bound`, what `call` binds by its name alone, or, where that is a class or its constructor and the callee writes
    /// template arguments and no scope, the class those arguments pick as [`Self::written_specialization`] picks it,
    /// through its first constructor where `bound` is one.
    fn bare_specialization(&self, call: &Call, (at, confidence): Bound) -> Result<Bound, Miss> {
        let argued = (call.written_callee)
            .is_some_and(|written| names_one_scope(self.graph.strings.resolve(written)));
        if !argued {
            return Ok((at, confidence));
        }
        if !self.is_constructor(self.graph.sym(at)) {
            return self.written_specialization(call, (at, confidence));
        }
        let Some(class) = self.class_of(at) else {
            return Ok((at, confidence));
        };
        let (picked, confidence) = self.written_specialization(call, (class, confidence))?;
        if picked == class {
            return Ok((at, confidence));
        }
        let constructor = (self.named(call.callee).iter().copied())
            .filter(|&other| {
                self.is_constructor(self.graph.sym(other))
                    && self.is_candidate(call, other)
                    && self.class_of(other) == Some(picked)
            })
            .min_by_key(|&other| self.graph.order_of(other));
        Ok((constructor.unwrap_or(picked), confidence))
    }

    // constraint: a member nested in a class can keep the class's whole qualified name, `ns::Widget::Kind`, which a
    // callee inside the namespace writes from the class alone, `Widget::Kind`
    fn nested_in_written_owner(&self, call: &Call) -> Option<SymbolAt> {
        let separator = self.conventions.scope_separator?;
        let strings = &self.graph.strings;
        let written = strings.resolve(call.callee);
        let (scope, name) = written.rsplit_once(separator)?;
        let owner = scope.rsplit(separator).next()?;
        let tail = &written[written.len() - owner.len() - separator.len() - name.len()..];
        let (owner, name) = (strings.get(owner)?, strings.get(name)?);
        self.named(name)
            .iter()
            .copied()
            .filter(|&at| {
                let symbol = self.graph.sym(at);
                symbol.owner == Some(owner)
                    && strings
                        .resolve(symbol.qualified_name)
                        .strip_suffix(tail)
                        .is_some_and(|head| head.ends_with(separator))
                    && self.is_candidate(call, at)
            })
            .min_by_key(|&at| (!self.sees(call.file, at), self.graph.order_of(at)))
    }

    // constraint: a use can name a value even where a call cannot target one, so every kind but a field and a variant
    // is a candidate, whatever `values_are_call_targets` says
    fn referenceable(&self, name: Str) -> Rc<Candidates<'g>> {
        derived(&self.referenceable, name, || {
            let named = self.named(name);
            let targets = named
                .iter()
                .copied()
                .filter(|&at| is_call_target_symbol(self.graph.sym(at)))
                .collect();
            Rc::new(Candidates::scanned(named, targets, false))
        })
    }

    // constraint: a member of a value binds through the type its path spells, or of the owner it names where receivers
    // name owners, and a path neither reaches binds nothing but in five cases: an empty path; a Go path the graph
    // cannot follow at all, not even to an imported or undeclared type; a C++ path to a type the graph holds that
    // declares no such member, nor does a base; a C++ path of fields, or an HLSL or DSHL one of a single bare name,
    // whose last class the graph cannot reach or gives the use no member; and a C++ or HLSL path to an element whose
    // class the graph does not hold or gives the use no member; those bind the one field of the name their own file
    // declares outside other bodies, or where the language says so, its includes' then theirs, or nothing where the
    // language leaves them unbound; the package, an import and the family bind a namesake too often, where a test table
    // or an anonymous struct holds the value
    fn member_use(&self, site: SymbolAt, name: Str, path: Option<Str>) -> Result<Bound, UseMiss> {
        if let Some(path) = path
            && self.reads_type_paths()
        {
            // constraint: a member taken without a call is a field or a method value, so every member kind binds but a
            // label
            match self.typed_member((site, path), name, |symbol| !symbol.flags.is_label()) {
                Typed::Member(at) => return Ok((at, confidence::RECEIVER)),
                Typed::Imported | Typed::Undeclared | Typed::NoMethod | Typed::PastBound => {
                    return Err(UseMiss::Elsewhere);
                }
                Typed::Unknown => {}
            }
        } else if let Some(owner) =
            path.filter(|&path| !self.graph.strings.resolve(path).is_empty())
            && let Some(found) = self.path_member(site, owner, name)
        {
            return found;
        }
        if self.conventions.untyped_members == UntypedMembers::Unbound {
            return Err(UseMiss::Ambiguous);
        }
        let body = self.holder(site).unwrap_or(site);
        let named = self.named(name);
        let mut fields = self
            .graph
            .in_file(named, site.file)
            .iter()
            .copied()
            .filter(|&at| {
                self.graph.sym(at).kind == SymbolKind::Field
                    && self.holder(at).is_none_or(|holder| holder == body)
            });
        match (fields.next(), fields.next()) {
            (Some(field), None) => Ok((field, self.file_field_tier(named, field))),
            (None, _) if self.conventions.untyped_members == UntypedMembers::IncludedField => {
                self.included_field(site.file, name)
            }
            (None, _) => Err(UseMiss::Ambiguous),
            (Some(_), Some(_)) => Err(UseMiss::AmbiguousField),
        }
    }

    /// The tier a member use on a value of no known type binds `field` at, the one of its name, whose symbols are
    /// `named`, that the use's own file declares.
    fn file_field_tier(&self, named: &[SymbolAt], field: SymbolAt) -> u8 {
        if self.conventions.untyped_members != UntypedMembers::FileFieldByName {
            return confidence::SAME_FILE;
        }
        let another = |&at: &SymbolAt| at != field && self.graph.sym(at).kind == SymbolKind::Field;
        if named.iter().any(another) {
            confidence::FIRST_PARTY
        } else {
            confidence::UNIQUE
        }
    }

    pub(crate) fn resolve_use(&self, file: u32, index: u32) -> Result<Bound, UseMiss> {
        let bound = self.bound_use(file, index)?;
        self.built_with(file, bound).ok_or(UseMiss::Elsewhere)
    }

    fn bound_use(&self, file: u32, index: u32) -> Result<Bound, UseMiss> {
        let site = self.graph.file(file).uses[index as usize];
        let at = SymbolAt::new(file, site.site_of());
        match site.receiver() {
            UseReceiver::Bare => {
                // constraint: a C# class can name a member as its type, and where a type stands the name is no member,
                // C# standard `basic-concepts.md`:1006
                let is_a_type_alone = site.access() == Access::Type
                    && self.conventions.namespace_types == NamespaceTypes::Enclosing;
                let member = if is_a_type_alone {
                    None
                } else {
                    self.class_scope_use(at, site.name)
                };
                member.unwrap_or_else(|| {
                    self.value_use((at, site.line()), site.name)
                        .ok_or(UseMiss::Elsewhere)
                })
            }
            UseReceiver::Qualifier(qualifier) => match self
                .binding(file, qualifier)
                .filter(|target| target.is_some() || !self.reads_modules())
            {
                Some(target) => {
                    // constraint: a qualifier bound to a module's file names what that module shows a call through it
                    if let Some(module) = target.and_then(|target| self.graph.slot_of(target)) {
                        return (self.module_export(&Call::bare(at, site.name), module))
                            .map_err(|_| UseMiss::Elsewhere);
                    }
                    let candidates = self.referenceable(site.name);
                    self.imported(&candidates, (file, target), Pick::PackageLevel)
                        .ok_or(UseMiss::Elsewhere)
                }
                // constraint: a walk that sees one file takes a sibling file's value for a qualifier, and Go lets no
                // package-level name share an import's, so a qualifier no import binds names a value
                None if self.reads_type_paths() => self.member_use(at, site.name, Some(qualifier)),
                // constraint: a script module is the file that declares it, so its own name as a qualifier names what
                // the bare name its file declares does
                None if self.graph.file(file).package == Some(qualifier) => {
                    (self.bare_use((file, site.line()), site.name)).ok_or(UseMiss::Elsewhere)
                }
                None => self
                    .required_definition(file, (qualifier, site.name), Pick::PackageLevel)
                    .map(|at| (at, confidence::IMPORT))
                    .ok_or(UseMiss::Elsewhere),
            },
            UseReceiver::Own => self.own_member(at, site.name),
            UseReceiver::Path(path) => self.member_use(at, site.name, path),
        }
    }

    fn value_use(&self, (site, line): (SymbolAt, u32), name: Str) -> Option<Bound> {
        let bare = || self.bare_use((site.file, line), name);
        // constraint: a file of any name can declare a member of a Kotlin package (Kotlin specification
        // `packages.md`:17), a class that Java code imports among them, so an import in either language that no file's
        // name answers can name one the graph holds
        let names_modules = !matches!(self.conventions.free_functions, FreeFunctions::Imported(_));
        let imported = || {
            bare().or_else(|| {
                let used = Call::bare(site, name);
                match self.imported_module_export(&used) {
                    Some(Ok(bound)) => Some(bound),
                    Some(Err(Miss::ExternalImport)) => None,
                    Some(Err(_)) => (self.imported_value(site, name))
                        .map(|bound| Self::guessed_past(site.file, bound)),
                    None if names_modules && self.imports_from_outside(&used) => None,
                    None => self.imported_value(site, name),
                }
            })
        };
        match self.conventions.value_uses {
            ValueUses::Imported => imported(),
            ValueUses::ImportedThenReached => {
                let bound = imported();
                match bound {
                    Some((at, _)) if self.graph.sym(at).kind != SymbolKind::Enum => bound,
                    _ => self
                        .reached_variable(site.file, name)
                        .or(bound)
                        .or_else(|| self.scripted_value(site.file, name)),
                }
            }
            ValueUses::Expanded => imported().or_else(|| {
                if self.is_native(name) {
                    return None;
                }
                self.implicit_value(name)
                    .or_else(|| self.expanded_value((site, line), name))
            }),
            ValueUses::Included => self.included_value(site.file, name),
            _ => bare().or_else(|| {
                self.reached_through_imports(site, name)
                    .and_then(Result::ok)
            }),
        }
    }

    pub(crate) fn is_native(&self, name: Str) -> bool {
        let name = self.graph.strings.resolve(name);
        self.conventions.native_names.contains(&name)
    }

    // constraint: a bare use names what a bare call of the name names through its file's imports of a module's file,
    // a named import before a glob, below the file's own definitions, which shadow both
    /// The definition that the imports of a file bind `name` to where the code of `site` reads it, or the miss of a
    /// name that leads outside the graph, or that a named import the graph cannot follow takes where a glob offers
    /// another definition; `None` where no import binds the name or the graph cannot follow it.
    pub(crate) fn reached_through_imports(
        &self,
        site: SymbolAt,
        name: Str,
    ) -> Option<Result<Bound, Miss>> {
        let call = Call::bare(site, name);
        match self.imported_module_export(&call) {
            settled @ Some(Ok(_) | Err(Miss::ExternalImport)) => settled,
            unsettled => {
                let globbed = self
                    .globbed_by_module(&call, (site.file, name), &mut Vec::new())
                    .ok()?;
                let own = self.graph.in_file(self.named(name), site.file);
                if own.iter().any(|&at| self.is_in_no_body(at)) {
                    return None;
                }
                let is_imported = unsettled.is_some() || self.binding(site.file, name).is_some();
                Some(if is_imported {
                    Err(Miss::NotExported)
                } else {
                    Ok(globbed)
                })
            }
        }
    }

    fn implicit_value(&self, name: Str) -> Option<Bound> {
        let module = self.conventions.module_seen_everywhere?;
        let is_implicit = |file: u32| self.is_file_of_module(file, module);
        self.one_declaring(self.named(name), is_implicit, |_| true)
            .map(|at| (at, confidence::INCLUDE))
    }

    // constraint: the graph expands no macro, and a macro's quoted code compiles in the file that expands it, which
    // requires the macro's file, so the files that include the use's file stand in for that file
    // constraint: quoted code records no read of a variable, a constant or an enum, and a name compiled where it is
    // written reads a global only of its own module or of a module that module requires (daslang
    // `src/ast/ast_infer_type_helper.cpp:1040`), so one of those the expanding files bind is a namesake of what a
    // binding the walk missed, or the runtime, holds
    fn expanded_value(&self, (site, line): (SymbolAt, u32), name: Str) -> Option<Bound> {
        let one_bound = |expanding: &mut dyn Iterator<Item = u32>| {
            let mut reached = expanding.filter_map(|file| {
                let includer = SymbolAt::new(file, FILE_SCOPE.0);
                self.bare_use((file, line), name)
                    .or_else(|| self.imported_value(includer, name))
                    .map(|(at, _)| at)
            });
            let first = reached.next()?;
            reached
                .all(|at| at == first)
                .then_some((first, confidence::UNIQUE))
        };
        one_bound(&mut self.graph.includers_of(site.file))
            .or_else(|| one_bound(&mut self.includers_past_re_exports(site.file).into_iter()))
            .filter(|&(at, _)| {
                !matches!(
                    self.graph.sym(at).kind,
                    SymbolKind::Variable | SymbolKind::Constant | SymbolKind::Enum
                )
            })
    }

    // constraint: a file that re-exports a macro's file hands the macro to every file that requires it, so those expand
    // the macro as well, however long the chain of re-exports
    fn includers_past_re_exports(&self, file: u32) -> HashSet<u32, FixedState> {
        let mut includers: HashSet<u32, FixedState> = HashSet::default();
        let mut passed: HashSet<u32, FixedState> = HashSet::default();
        let mut pending = vec![file];
        while let Some(current) = pending.pop() {
            let path = self.graph.file(current).path;
            pending.extend(self.graph.includers_of(current).filter(|&includer| {
                includers.insert(includer);
                let re_exports = &self.graph.file(includer).re_exports;
                re_exports.iter().any(|it| it.source_file == Some(path)) && passed.insert(includer)
            }));
        }
        includers
    }

    // constraint: a module imports a name its source exports, so an included file's unexported namesake binds only
    // where no export and no re-export offers the name, as Python imports a name whatever its underscore says
    fn imported_value(&self, site: SymbolAt, name: Str) -> Option<Bound> {
        let named = self.named(name);
        let includes = self.includes(site.file);
        let declaring = |exported: bool| {
            includes.iter().filter_map(move |&included| {
                let declared = self.graph.in_file(named, included).iter().copied();
                let declared =
                    declared.filter(move |&at| self.graph.sym(at).exported() == exported);
                self.pick(Pick::PackageLevel, declared)
            })
        };
        let mut exporting = declaring(true);
        match (exporting.next(), exporting.next()) {
            (Some(at), None) => return Some((at, confidence::INCLUDE)),
            (Some(_), Some(_)) => return None,
            (None, _) => {}
        }
        let call = Call::bare(site, name);
        let mut walk = ReExportWalk {
            cascade: self,
            pick: Pick::FreeTarget(&call),
            visited: HashSet::default(),
        };
        let mut renamed = includes
            .iter()
            .filter_map(|&included| walk.follow(included, name));
        match (renamed.next(), renamed.next()) {
            (Some(at), None) => return Some((at, confidence::RE_EXPORT)),
            (Some(at), Some(other)) if at == other => return Some((at, confidence::RE_EXPORT)),
            (Some(_), Some(_)) => return None,
            (None, _) => {}
        }
        let mut unexported = declaring(false);
        match (unexported.next(), unexported.next()) {
            (Some(at), None) => Some((at, confidence::INCLUDE)),
            (Some(_), Some(_)) => None,
            (None, _) => self.reached_value(site.file, named),
        }
    }

    // constraint: a file and everything it includes compile as one script, so a name no direct include offers binds the
    // one file of those the includes reach in turn that declares it; two such files bind neither, as two direct
    // includes do
    fn reached_value(&self, file: u32, named: &[SymbolAt]) -> Option<Bound> {
        if self.conventions.value_uses != ValueUses::ImportedThenReached {
            return None;
        }
        self.one_reached(file, named, |_| true)
            .map(|at| (at, confidence::INCLUDE))
    }

    // constraint: a DSHL `interval` names the ranges of the global of its name, whichever file writes it, and the
    // compiler reads the global, so the one variable a file's closure holds takes a read an interval would take or tie
    fn reached_variable(&self, file: u32, name: Str) -> Option<Bound> {
        let variable = |at: SymbolAt| self.graph.sym(at).kind == SymbolKind::Variable;
        self.one_reached(file, self.named(name), variable)
            .map(|at| (at, confidence::INCLUDE))
    }

    // constraint: an included file compiles inside every script that includes it, so a name its closure leaves open
    // binds the one file of all those scripts that declares it; each game's copy of a file declares it again, so of
    // several the copy nearest the use binds
    fn scripted_value(&self, file: u32, name: Str) -> Option<Bound> {
        let compiled_with = |declaring: u32| self.share_an_include_root(file, declaring);
        let mut declaring = self
            .declaring(self.named(name), compiled_with, |_| true)
            .peekable();
        let first = declaring.next()?;
        if declaring.peek().is_none() {
            return Some((first, confidence::UNIQUE));
        }
        self.nearest_copy(file, std::iter::once(first).chain(declaring))
            .map(|at| (at, confidence::UNIQUE))
    }

    // constraint: nothing in a tree marks a game, and a library under the top directory of one game's tree is no part
    // of it, so a copy counts as the use's own only past that directory; two copies equally near bind neither
    fn nearest_copy(&self, file: u32, copies: impl Iterator<Item = SymbolAt>) -> Option<SymbolAt> {
        let dir = |file: u32| self.graph.strings.resolve(self.graph.file(file).dir);
        let own = dir(file);
        let mut nearest = (1, None);
        for at in copies {
            let shared = path::shared_segments(dir(at.file), own);
            if shared > nearest.0 {
                nearest = (shared, Some(at));
            } else if shared == nearest.0 {
                nearest.1 = None;
            }
        }
        nearest.1
    }

    fn one_reached(
        &self,
        file: u32,
        named: &[SymbolAt],
        wanted: impl Fn(SymbolAt) -> bool + Copy,
    ) -> Option<SymbolAt> {
        if named.is_empty() {
            return None;
        }
        let closure = self.closure(file);
        self.one_declaring(
            named,
            |declaring| closure.binary_search(&declaring).is_ok(),
            wanted,
        )
    }

    fn one_declaring(
        &self,
        named: &[SymbolAt],
        in_scope: impl Fn(u32) -> bool,
        wanted: impl Fn(SymbolAt) -> bool + Copy,
    ) -> Option<SymbolAt> {
        let mut declaring = self.declaring(named, in_scope, wanted);
        match (declaring.next(), declaring.next()) {
            (Some(at), None) => Some(at),
            _ => None,
        }
    }

    fn declaring<'n>(
        &'n self,
        named: &'n [SymbolAt],
        in_scope: impl Fn(u32) -> bool + 'n,
        wanted: impl Fn(SymbolAt) -> bool + Copy + 'n,
    ) -> impl Iterator<Item = SymbolAt> + 'n {
        named
            .chunk_by(|left, right| left.file == right.file)
            .filter(move |defined| in_scope(defined[0].file))
            .filter_map(move |defined| {
                let wanted = defined.iter().copied().filter(move |&at| wanted(at));
                self.pick(Pick::PackageLevel, wanted)
            })
    }

    // constraint: where only a module's path reaches a free item, a name written without a path reads the item of the
    // innermost inline module that holds its line and declares the name; the modules that hold one line nest, so the
    // longest qualifier is the innermost, of two items of one module, as `#[cfg]` writes, the first binds, and a module
    // is no value, so one of the name leaves the item outside it that a glob brings in
    fn declared_value(&self, named: &[SymbolAt], (file, line): (u32, u32)) -> Option<SymbolAt> {
        let declared = self.graph.in_file(named, file).iter().copied();
        if self.conventions.member_calls != MemberCalls::ModulePaths {
            return self.pick(Pick::PackageLevel, declared);
        }
        declared
            .rev()
            .filter(|&at| {
                self.is_package_level(at)
                    && self.graph.sym(at).kind != SymbolKind::Namespace
                    && self.held_around(at, line)
            })
            .max_by_key(|&at| self.graph.qualifier(at).map_or(0, str::len))
    }

    fn bare_use(&self, (file, line): (u32, u32), name: Str) -> Option<Bound> {
        let stored = self.graph.file(file);
        let named = self.named(name);
        if let Some(at) = self.declared_value(named, (file, line)) {
            return Some((at, confidence::SAME_FILE));
        }
        if !self.bindings(file).dot_dirs.is_empty()
            && let Some(at) = self.dot_imported(&self.referenceable(name), file, Pick::PackageLevel)
        {
            return Some((at, confidence::IMPORT));
        }
        if !self.conventions.directory_packages {
            return None;
        }
        let in_package = named.iter().copied().filter(|&at| {
            let declaring = self.graph.file(at.file);
            declaring.dir == stored.dir && declaring.package == stored.package
        });
        self.pick(Pick::PackageLevel, in_package)
            .map(|at| (at, confidence::PACKAGE))
    }
}

/// The confidence at which a call binds a member of a class that a call of the class binds at `confidence`.
const fn member_tier_of(confidence: u8) -> u8 {
    if confidence >= confidence::INCLUDE {
        confidence::RECEIVER
    } else {
        confidence
    }
}

type ImportedDir = Option<Str>;

#[derive(Debug, Clone, Copy)]
enum Pick<'c> {
    FreeTarget(&'c Call),
    PackageLevel,
}

struct ReExportWalk<'c, 'g> {
    cascade: &'c Cascade<'g>,
    pick: Pick<'c>,
    visited: HashSet<(u32, Str), FixedState>,
}

impl ReExportWalk<'_, '_> {
    // constraint: each barrel is searched once under each name, so a chain of any length ends
    fn follow(&mut self, file: u32, target: Str) -> Option<SymbolAt> {
        let cascade = self.cascade;
        if !self.visited.insert((file, target)) {
            return None;
        }
        let re_exports = &cascade.graph.file(file).re_exports;
        let names_it = re_exports
            .iter()
            .any(|re_export| re_export.local_name == target);
        for re_export in re_exports {
            let wanted = if re_export.local_name == target {
                re_export.source_name
            } else if !names_it && Some(re_export.local_name) == cascade.star {
                target
            } else {
                continue;
            };
            let Some(source) = re_export
                .source_file
                .and_then(|path| cascade.graph.slot_of(path))
            else {
                continue;
            };
            let defined = cascade.graph.in_file(cascade.named(wanted), source);
            if let Some(at) = cascade.pick(self.pick, defined.iter().copied()) {
                return Some(at);
            }
            if let Some(at) = self.follow(source, wanted) {
                return Some(at);
            }
        }
        None
    }
}

fn ends_in_a_constant(written: &str, separator: &str) -> bool {
    written
        .rsplit(separator)
        .next()
        .is_some_and(|last| last.starts_with(|first: char| first.is_ascii_uppercase()))
}

// constraint: a constant is looked up from the scopes around its use outward, so `Version` inside `module Gem` names
// `Gem::Version`, and elsewhere only a type of that whole name
/// Whether `written`, a constant path that `separator` joins, used inside the definition qualified as `from`, names
/// the type qualified as `qualified`: the whole name, or that name inside a scope that encloses `from`.
fn spelled_from(from: &str, (written, separator): (&str, &str), qualified: &str) -> bool {
    qualified == written
        || qualified
            .strip_suffix(written)
            .and_then(|scope| scope.strip_suffix(separator))
            .and_then(|scope| from.strip_prefix(scope))
            .is_some_and(|inside| {
                !inside.starts_with(|next: char| next.is_alphanumeric() || next == '_')
            })
}

pub(crate) const fn derives(kind: SymbolKind) -> bool {
    matches!(
        kind,
        SymbolKind::Class | SymbolKind::Struct | SymbolKind::Interface | SymbolKind::Trait
    )
}

/// Whether `qualified` is the name `written` spells from `scope`, `scope::written`, or `written` from the global scope.
fn spelled_in(qualified: &str, written: &str, scope: &str) -> bool {
    qualified.strip_suffix(written).is_some_and(|head| {
        head.strip_suffix("::") == Some(scope) || head.is_empty() && scope.is_empty()
    })
}
