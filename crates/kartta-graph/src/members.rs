use std::cell::OnceCell;
use std::cmp::{Ordering, Reverse};
use std::rc::Rc;

use foldhash::fast::FixedState;
use hashbrown::HashSet;
use kartta_lang::{
    Accessor, IncludeReach, MemberCalls, NamespaceTypes, ReceiverMembers, Receivers, SymbolKind,
};

use crate::candidates::{Candidates, INDEXED_FROM};
use crate::confidence;
use crate::extensions::only;
use crate::resolve::{
    Bound, Call, Cascade, Meaning, THROUGH_INCLUDES_MAX_DEFINITIONS, UseMiss, derived, derives,
};
use crate::scope::{Scoped, Shape, fields_spelled};
use crate::stored::{Parent, SymbolAt};
use crate::strings::Str;
use crate::twins::{Twin, kept, unargued};

/// What the bases of a type hold under a name, searched in the order they are written, each before the next.
enum Inherited {
    Member(SymbolAt),
    Nothing,
    /// A base the graph cannot name without a guess comes first, so the member may be its.
    Unknown,
}

/// The definitions of one name a data site can bind: the fields, and the values and functions a namespace or the file
/// scope holds.
#[derive(Debug)]
pub(crate) struct DataNamed<'g> {
    fields: Candidates<'g>,
    values: Vec<SymbolAt>,
}

impl<'g> Cascade<'g> {
    pub(crate) fn data_named(&self, name: Str) -> Rc<DataNamed<'g>> {
        derived(&self.data_named, name, || {
            let named = self.named(name);
            let (fields, values): (Vec<SymbolAt>, Vec<SymbolAt>) = named
                .iter()
                .copied()
                .filter(|&at| {
                    let symbol = self.graph.sym(at);
                    symbol.kind == SymbolKind::Field
                        || (matches!(
                            symbol.kind,
                            SymbolKind::Variable | SymbolKind::Constant | SymbolKind::Function
                        ) && symbol.owner.is_none()
                            && self.holder(at).is_none())
                })
                .partition(|&at| self.graph.sym(at).kind == SymbolKind::Field);
            let fields = if named.len() < INDEXED_FROM {
                Candidates::scanned(named, fields, false)
            } else {
                Candidates::indexed(self.graph, named, fields, Vec::new())
            };
            Rc::new(DataNamed { fields, values })
        })
    }

    // constraint: `this` and `self` reach the members the class around the use declares, and failing those the ones
    // a base declares, where every base searched before is found without a guess; a use in a function local to a
    // method reaches the method's class; where a bare name in a member reads the class first, the own receiver reaches
    // the field that lookup finds and nothing else
    pub(crate) fn own_member(&self, site: SymbolAt, name: Str) -> Result<Bound, UseMiss> {
        let owner = self.receiver_owner(site);
        if self.implicit_receiver() {
            return owner
                .and_then(|own| self.class_member(site, own, name))
                .unwrap_or(Err(UseMiss::Elsewhere));
        }
        let owner = owner.ok_or(UseMiss::Ambiguous)?;
        // constraint: a script declares classes of one name in several of its functions, and a Quirrel instance holds
        // the slots of its own class body and of its bases alone (`SQClass::SQClass`, `squirrel/sqclass.cpp`)
        let class_body = (self.conventions.receiver_members
            == ReceiverMembers::InheritedUpToFields)
            .then(|| self.class_around(site, owner))
            .flatten();
        let own = class_body.map_or_else(
            || self.member_in(site.file, (owner, false), name),
            |class| self.declared_by(class, name),
        );
        if let Some(at) = own {
            return Ok((at, confidence::RECEIVER));
        }
        let class = class_body
            .or_else(|| self.class_around(site, owner))
            .ok_or(UseMiss::Ambiguous)?;
        self.inherited_member(&[class], name)
    }

    /// A bare name, looked up as C++ looks one up inside a member, where a bare name in a member reads the class
    /// first: the field of the enclosing member's class or of a base, and `None` where neither may hold the name.
    pub(crate) fn class_scope_use(
        &self,
        site: SymbolAt,
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        if !self.implicit_receiver() {
            return None;
        }
        self.receiver_owner(site)
            .and_then(|own| self.class_member(site, own, name))
    }

    fn receiver_owner(&self, site: SymbolAt) -> Option<Str> {
        self.graph.sym(site).owner.or_else(|| {
            self.holder(site)
                .and_then(|holder| self.graph.sym(holder).owner)
        })
    }

    /// The member of the owner a receiver path names, a class's own method first for a path on the class, or `None`
    /// where the path leaves the use to the tiers that read no owner.
    pub(crate) fn path_member(
        &self,
        site: SymbolAt,
        path: Str,
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        let strings = &self.graph.strings;
        let spelled = strings.resolve(path);
        if self.conventions.base_receivers.contains(&spelled) {
            return Some(self.base_member(site, name));
        }
        if self.conventions.receivers == Receivers::ReturnPaths
            && let Some((owner, field)) = spelled.rsplit_once("::.")
        {
            return self.member_through_a_field(site, (owner, field), name);
        }
        if spelled.starts_with('|') {
            return self.member_of_a_union(site, path, name);
        }
        if self.conventions.receivers == Receivers::ReturnPaths
            && let Some((head, rest)) = spelled.split_once("()")
        {
            let called = head.rsplit_once("::").unwrap_or(("", head));
            let call = Call::bare(site, name);
            let (owner, returned_from, most) = self.owner_of_a_path(&call, called, rest)?;
            let found = self.member_of_a_union(returned_from, owner, name)?;
            return Some(found.map(|(at, tier)| (at, tier.min(most))));
        }
        if let Some(element) = spelled.strip_suffix("[]")
            && fields_spelled(spelled).is_none()
        {
            return self.member_of_element(site, element, name);
        }
        if self.conventions.receivers == Receivers::FieldChains
            && let Some(chain) = fields_spelled(spelled)
        {
            return self.member_of_fields(site, chain, name);
        }
        let owned = match self.graph.class_named(spelled) {
            Some(class) => match strings.get(class) {
                Some(class) => (class, true),
                None => return Some(Err(UseMiss::Elsewhere)),
            },
            None => (path, false),
        };
        if self.conventions.include_reach != IncludeReach::Transitive {
            return Some(self.owner_member(site, owned, name));
        }
        self.included_owner_member(site, owned, name)
    }

    /// The member of the type that the field `field` of `owner` holds, which the file that declares the field names, or
    /// `None` where the path reaches no field of a known type.
    fn member_through_a_field(
        &self,
        site: SymbolAt,
        (owner, field): (&str, &str),
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        let strings = &self.graph.strings;
        let (mut at, most) = self
            .path_member(site, strings.get(owner)?, strings.get(field)?)?
            .ok()?;
        if self.graph.sym(at).kind != SymbolKind::Field {
            at = self.graph.accessor_of(at, Accessor::Getter)?;
        }
        let held = (self.graph.file(at.file).value_types(at.index))
            .filter(|&held| !strings.resolve(held).starts_with('?'))?;
        let found = self.member_of_a_union(at, held, name)?;
        let is_likely = most <= confidence::UNIQUE;
        Some(found.map(|(at, tier)| (at, if is_likely { tier.min(most) } else { tier })))
    }

    // constraint: TypeScript looks a property of a union up in each of its types
    // (`src/compiler/checker.ts:15578-15583`, TypeScript 7.0.2), so a use names no one member where the types have
    // different ones
    /// The member that one type of `union` declares or inherits, or `None` where no type has one.
    fn member_of_a_union(
        &self,
        site: SymbolAt,
        union: Str,
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        self.held_types(site, union, Meaning::Type)
            .iter()
            .map(|held| {
                let declared = held.types.iter().find_map(|&ty| self.declared_by(ty, name));
                let found = declared.map_or_else(
                    || self.inherited_member(&held.types, name),
                    |at| Ok((at, confidence::RECEIVER)),
                );
                found.map(|(at, tier)| (at, tier.min(held.tier)))
            })
            .filter(|found| *found != Err(UseMiss::Elsewhere))
            .reduce(|one, other| match (one, other) {
                (Ok((at, tier)), Ok((again, second))) if at == again => Ok((at, tier.max(second))),
                _ => Err(UseMiss::Ambiguous),
            })
    }

    // constraint: a member read on the base receiver is one of the class the enclosing class extends, C# standard
    // `expressions.md`:3036, which a language writes as its first base, in any one of the parts of a type declared in
    // several, while the first base of another part may be an interface
    /// The member of the class that the class around `site` extends, or of a base above it.
    fn base_member(&self, site: SymbolAt, name: Str) -> Result<Bound, UseMiss> {
        let class = self.class_of(site).ok_or(UseMiss::Elsewhere)?;
        let mut missed = UseMiss::Elsewhere;
        for part in self.parts(class) {
            let Some(base) = self.graph.file(part.file).parents_of(part.index).first() else {
                continue;
            };
            match self.owner_member(part, (base.written, false), name) {
                Ok((at, _)) if self.is_on_an_interface(at) => {}
                Ok(bound) => return Ok(bound),
                Err(miss) => missed = miss,
            }
        }
        Err(missed)
    }

    pub(crate) fn is_on_an_interface(&self, at: SymbolAt) -> bool {
        self.class_of(at)
            .is_some_and(|class| self.graph.sym(class).kind == SymbolKind::Interface)
    }

    // constraint: a receiver path names the owner of the member, as a call's receiver names one, declared in the
    // use's file or in the one file of those it includes that declares a member of the name under it
    fn owner_member(
        &self,
        site: SymbolAt,
        (owner, on_a_class): (Str, bool),
        name: Str,
    ) -> Result<Bound, UseMiss> {
        let owner = self.unaliased_path(site.file, owner);
        if let Some(at) = self.member_in(site.file, (owner, on_a_class), name) {
            return Ok((at, confidence::RECEIVER));
        }
        if self.conventions.member_calls == MemberCalls::ModulePaths {
            return (self.member_of_the_type_read(site, (owner, name)))
                .map(|at| (at, confidence::RECEIVER))
                .ok_or(UseMiss::Elsewhere);
        }
        let includes = self.includes(site.file);
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        let class_of = |at| self.graph.enclosing_scope(at, separator);
        let declared = includes
            .iter()
            .filter_map(|&included| self.member_in(included, (owner, on_a_class), name));
        if let Some(at) = self.nearest_import((site, owner), declared, class_of)? {
            return Ok((at, confidence::RECEIVER));
        }
        let mut in_module = includes
            .iter()
            .flat_map(|&included| self.graph.in_file(self.named(name), included))
            .copied()
            .filter(|&at| self.is_module_member(at, owner));
        match (in_module.next(), in_module.next()) {
            (Some(at), None) => return Ok((at, confidence::RECEIVER)),
            (Some(_), Some(_)) => return Err(UseMiss::Ambiguous),
            (None, _) => {}
        }
        let Some(ty) = self.type_seen_from(site, owner, |_| true) else {
            let is_of_any = self.reads_types_through_imports()
                && (self.held_types(site, owner, Meaning::Type).iter())
                    .any(|held| held.name == Str::EMPTY);
            return Err(if is_of_any {
                UseMiss::Ambiguous
            } else {
                UseMiss::Elsewhere
            });
        };
        if let Some(at) = self.declared_by(ty, name) {
            return Ok((at, confidence::RECEIVER));
        }
        self.inherited_member(&[ty], name)
    }

    // constraint: where includes paste text in place, an owner names a class by its bare name, which several classes
    // can share, the path's scopes telling namesakes apart, and a name the graph holds no type of names a class outside
    // it, whose namesake fields are not meant; a member taken without a call is a field, or a method taken as a value,
    // `&Class::draw`, which binds as a call to it does, the first of namesakes of one qualified name among them, so the
    // use keeps an edge to the method where namesakes would leave it none; a class without the field binds the field of
    // the one base that declares it, and a type the graph holds that neither does, an alias most often, leaves the
    // field to the tiers that read no type; of namesake classes without the field, the bases searched are those of the
    // one the spelling names, else those of the first, whose field of the name is the one meant most often (ADR 3.65)
    fn included_owner_member(
        &self,
        site: SymbolAt,
        (path, on_a_class): (Str, bool),
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        if let Some(chain) = fields_spelled(self.graph.strings.resolve(path)) {
            return self.member_of_fields(site, chain, name);
        }
        let Some(owner) = self.bare_owner(path) else {
            let value = self.namespace_value(site, path, &self.data_named(name));
            return Some(value.ok_or(UseMiss::Elsewhere));
        };
        let written = self.spelling(path);
        let named = self.data_named(name);
        let value = self.namespace_value(site, path, &named);
        self.member_of_owner(site, (owner, written, on_a_class), (name, &named, value))
    }

    // constraint: a chain of fields reaches the class its last field is declared as, where every field of it is found;
    // in C++ a chain the graph cannot follow, or whose class gives the use no member, is left to the tiers that read no
    // type, as a use on an operand of no declared class is, since a class whose name a macro spells holds no member the
    // graph sees; HLSL's vector and matrix types, `uint2`, are no struct the graph holds, so there such a chain binds
    // nothing, as a call through it does, since the one field of its name in the file, another struct's `x`, is not the
    // one read, but for one link of a bare name, which may be a global the caller's struct does not declare
    fn member_of_fields(
        &self,
        site: SymbolAt,
        chain: (&'g str, &'g str),
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        let found = self
            .class_of_fields(&Call::bare(site, name), chain)
            .and_then(|(owner, spelled)| {
                let named = self.data_named(name);
                self.member_of_owner(site, (owner, Some(&spelled), false), (name, &named, None))
            });
        match found {
            Some(Ok(bound)) => Some(Ok(bound)),
            _ if self.conventions.include_reach == IncludeReach::Transitive
                || is_a_bare_name(chain) =>
            {
                None
            }
            _ => Some(Err(UseMiss::Elsewhere)),
        }
    }

    // constraint: C++ and HLSL read `E1[E2]` on a pointer or an array as the element it holds, whose member is
    // looked up in that class; a class whose name a macro spells holds no member the graph sees, so where the
    // element's class gives the use no member, the use is left to the tiers that read no type, as a chain's is, while
    // namesake classes the lookup cannot tell apart keep it ambiguous, since those tiers bind another class's field
    /// The member of the class an element of a local or a parameter holds, spelled as the element's path spells it, or
    /// `None` where that class gives the use no member.
    fn member_of_element(
        &self,
        site: SymbolAt,
        element: &'g str,
        name: Str,
    ) -> Option<Result<Bound, UseMiss>> {
        let class = unargued(element);
        let bare = match self.conventions.scope_separator {
            Some(separator) => class.rsplit(separator).next()?,
            None => class,
        };
        let owner = self.graph.strings.get(bare)?;
        let found = if self.conventions.include_reach == IncludeReach::Transitive {
            let named = self.data_named(name);
            self.member_of_owner(site, (owner, Some(element), false), (name, &named, None))?
        } else {
            self.owner_member(site, (owner, false), name)
        };
        (!matches!(found, Err(UseMiss::Elsewhere))).then_some(found)
    }

    fn member_of_owner(
        &self,
        site: SymbolAt,
        (owner, written, on_a_class): (Str, Option<&str>, bool),
        (name, named, value): (Str, &DataNamed<'_>, Option<Bound>),
    ) -> Option<Result<Bound, UseMiss>> {
        let declared = named.fields.with_owner(self.graph, owner);
        if let Some(found) = self.reached_owner(site, &declared, written) {
            return Some(self.unless_namespace_value(found, value));
        }
        let mut methods: Vec<SymbolAt> = self
            .named(name)
            .iter()
            .copied()
            .filter(|&at| {
                let symbol = self.graph.sym(at);
                symbol.kind == SymbolKind::Method && symbol.owner == Some(owner)
            })
            .collect();
        if methods
            .iter()
            .any(|&at| self.is_of_the_kind(on_a_class, at))
        {
            methods.retain(|&at| self.is_of_the_kind(on_a_class, at));
        }
        if !methods.is_empty() {
            let found = match self.nearest_to(site, &methods, written) {
                Some(Twin::Member(at) | Twin::Namesake(at)) => Ok((at, confidence::RECEIVER)),
                _ => Err(UseMiss::Ambiguous),
            };
            return Some(self.unless_namespace_value(found, value));
        }
        if let Some(value) = value {
            return Some(Ok(value));
        }
        let types: Vec<SymbolAt> = self
            .named(owner)
            .iter()
            .copied()
            .filter(|&at| self.graph.sym(at).kind.is_type())
            .collect();
        let Some(ty) = self.nearest_to(site, &types, written) else {
            return Some(Err(UseMiss::Elsewhere));
        };
        self.inherited_by(site, ty.member(), named)
    }

    // constraint: a class member is found by its class's bare name, so a namesake class elsewhere, `other::detail`,
    // holds a member of what `cfg::detail::scale` spells; a namespace value of the qualified name the scope and the
    // name spell is meant before it, unless the member takes that qualified name itself, as the class the scope names
    // shares it with its out-of-class definition
    fn unless_namespace_value(
        &self,
        found: Result<Bound, UseMiss>,
        value: Option<Bound>,
    ) -> Result<Bound, UseMiss> {
        match (found, value) {
            (Ok((member, _)), Some((value, _)))
                if self.graph.sym(member).qualified_name
                    == self.graph.sym(value).qualified_name =>
            {
                found
            }
            (_, Some(value)) => Ok(value),
            (found, None) => found,
        }
    }

    // constraint: a scope that holds no member of the name names a namespace, which emits no symbol, so its value is
    // the one outside every owner whose qualified name is the scope and the name; C++ looks a qualified name up from
    // the scopes around the use outward, `detail::scale` inside `cfg` naming `cfg::detail::scale` first, and from the
    // root alone where the scope is written from it; a member's own qualified name leaves its namespaces out, so the
    // scopes around it are its class's; the value must lie in a file the use's file reaches
    fn namespace_value(&self, site: SymbolAt, path: Str, named: &DataNamed<'_>) -> Option<Bound> {
        let separator = self.conventions.scope_separator?;
        let strings = &self.graph.strings;
        let written = strings.resolve(path);
        let (written, rooted) = written
            .strip_prefix(separator)
            .map_or((written, false), |written| (written, true));
        let around = self.scope_around(site);
        let depth_of = |at: SymbolAt| {
            let symbol = self.graph.sym(at);
            let scope = strings
                .resolve(symbol.qualified_name)
                .strip_suffix(strings.resolve(symbol.name))?
                .strip_suffix(separator)?
                .strip_suffix(written)?;
            if scope.is_empty() {
                return Some(0);
            }
            let enclosing = scope.strip_suffix(separator)?;
            let inside = around
                .strip_prefix(enclosing)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(separator));
            (!rooted && inside).then_some(enclosing.len() + separator.len())
        };
        let (at, depth) = named
            .values
            .iter()
            .copied()
            .filter_map(|at| depth_of(at).map(|depth| (at, depth)))
            .filter(|&(at, _)| self.reaches(site.file, at.file))
            .min_by_key(|&(at, depth)| (Reverse(depth), self.graph.order_of(at)))?;
        let confidence = if depth == 0 {
            confidence::QUALIFIED
        } else {
            confidence::QUALIFIED_TAIL
        };
        Some((at, confidence))
    }

    // constraint: past the use's own file a field binds only where it is the one field of its name in the files the
    // file includes, then in those it reaches, for a name few fields share; a guess across the family binds a field
    // whose real namesake the graph never extracted
    pub(crate) fn included_field(&self, file: u32, name: Str) -> Result<Bound, UseMiss> {
        let named = self.data_named(name);
        let fields = named.fields.targets.as_slice();
        let one = |found: &[SymbolAt]| match found {
            [at] => Ok((*at, confidence::INCLUDE)),
            _ => Err(UseMiss::AmbiguousField),
        };
        let included: Vec<SymbolAt> = self
            .includes(file)
            .iter()
            .flat_map(|&included| self.graph.in_file(fields, included))
            .copied()
            .collect();
        if !included.is_empty() || fields.len() > THROUGH_INCLUDES_MAX_DEFINITIONS {
            return one(&included);
        }
        let closure = self.closure(file);
        let reached: Vec<SymbolAt> = fields
            .iter()
            .copied()
            .filter(|at| at.file != file && closure.binary_search(&at.file).is_ok())
            .collect();
        one(&reached)
    }

    // constraint: a value binds where its file declares the name, else where the files it includes do, else, for a
    // name few values share, where the files those reach do; several values of the name in the first tier that holds
    // one bind none, and a declaration in a header and its definition share the qualified name and count once
    pub(crate) fn included_value(&self, file: u32, name: Str) -> Option<Bound> {
        let named = self.data_named(name);
        let values = named.values.as_slice();
        if values.is_empty() {
            return None;
        }
        let in_file = self.graph.in_file(values, file);
        if !in_file.is_empty() {
            return self
                .one_value(in_file)
                .map(|at| (at, confidence::SAME_FILE));
        }
        let included: Vec<SymbolAt> = self
            .includes(file)
            .iter()
            .flat_map(|&included| self.graph.in_file(values, included))
            .copied()
            .collect();
        if !included.is_empty() {
            return self
                .one_value(&included)
                .map(|at| (at, confidence::INCLUDE));
        }
        if values.len() > THROUGH_INCLUDES_MAX_DEFINITIONS {
            return None;
        }
        let closure = self.closure(file);
        let reached: Vec<SymbolAt> = values
            .iter()
            .copied()
            .filter(|at| closure.binary_search(&at.file).is_ok())
            .collect();
        self.one_value(&reached).map(|at| (at, confidence::INCLUDE))
    }

    // constraint: the class scope binds the own class's field, else a base's field only where the lookup a bare call
    // makes certainly finds that base's, as one where a free definition of the name may be meant binds the wrong
    // namesake most often
    fn class_member(&self, site: SymbolAt, own: Str, name: Str) -> Option<Result<Bound, UseMiss>> {
        let named = self.data_named(name);
        let fields = named.fields.targets.as_slice();
        if fields.is_empty() {
            return None;
        }
        // constraint: namespaces share the names of classes, and a using directive can bring in a namesake of the use's
        // class, whose members are no members of this one, C# standard `expressions.md` 12.8.4
        if self.conventions.namespace_types == NamespaceTypes::Enclosing
            && let Some(class) = self.class_of(site)
            && let Some(field) =
                (self.field_of(class, fields)).filter(|&field| !self.is_explicit(field))
        {
            return Some(Ok((field, confidence::RECEIVER)));
        }
        let held = named.fields.with_owner(self.graph, own);
        let reached = kept(&held, |&at| !self.is_explicit(at));
        if let Some(found) = self.reached_owner(site, &reached, self.spelling(own)) {
            return Some(found);
        }
        let call = Call::bare(site, name);
        let reach = self.reach(&call, &named.fields)?;
        let targets = fields.iter().copied();
        match self.shape(&call, &targets, Some(&reach)) {
            Shape::Inherited(reach) => {
                let inherited = Shape::Inherited(reach);
                let admitted: Vec<SymbolAt> =
                    targets.filter(|&at| self.admits(&inherited, at)).collect();
                let owner = self.graph.sym(*admitted.first()?).owner;
                if admitted.iter().all(|&at| self.graph.sym(at).owner == owner) {
                    self.reached_owner(site, &admitted, None)
                } else {
                    Some(Err(UseMiss::AmbiguousField))
                }
            }
            Shape::FreeOrInherited(_) => Some(Err(UseMiss::AmbiguousField)),
            _ => None,
        }
    }

    fn inherited_by(
        &self,
        site: SymbolAt,
        ty: SymbolAt,
        named: &DataNamed<'_>,
    ) -> Option<Result<Bound, UseMiss>> {
        let inherited: Vec<SymbolAt> = named
            .fields
            .targets
            .iter()
            .copied()
            .filter(|&at| {
                self.graph
                    .sym(at)
                    .owner
                    .is_some_and(|owner| self.has_ancestor(ty, owner))
            })
            .collect();
        let owner = self.graph.sym(*inherited.first()?).owner;
        if !inherited
            .iter()
            .all(|&at| self.graph.sym(at).owner == owner)
        {
            return Some(Err(UseMiss::AmbiguousField));
        }
        self.reached_owner(site, &inherited, None)
    }

    fn one_value(&self, values: &[SymbolAt]) -> Option<SymbolAt> {
        let (&first, others) = values.split_first()?;
        let qualified = self.graph.sym(first).qualified_name;
        others
            .iter()
            .all(|&at| self.graph.sym(at).qualified_name == qualified)
            .then_some(first)
    }

    /// The field of `owned` the use's file reaches at the receiver's confidence, of the class `written` names where
    /// namesakes hold it, an ambiguous use where it reaches none or names no one class, and `None` where `owned` is
    /// empty.
    fn reached_owner(
        &self,
        site: SymbolAt,
        owned: &[SymbolAt],
        written: Option<&str>,
    ) -> Option<Result<Bound, UseMiss>> {
        if owned.is_empty() {
            return None;
        }
        Some(match self.nearest_to(site, owned, written) {
            Some(Twin::Member(at)) => Ok((at, confidence::RECEIVER)),
            _ => Err(UseMiss::AmbiguousField),
        })
    }

    // constraint: owners of one bare name in several places, a vendored copy of a class beside another, are told apart
    // by what the file sees: its own definitions and its includes', then those its includes reach; one it reaches
    // neither way is another class of the name half the time, its namesake in a copy of the library or an SDK's; of
    // namesakes in the nearer of the two, the one the receiver's spelling names; a member defined in a file its class's
    // header includes, an inline implementation header, sees what the file of its declaration sees as well, as the
    // translation unit holds the class header's text before it
    fn nearest_to(
        &self,
        site: SymbolAt,
        owned: &[SymbolAt],
        written: Option<&str>,
    ) -> Option<Twin> {
        if owned.is_empty() {
            return None;
        }
        let file = site.file;
        let closure = OnceCell::new();
        let in_closure = |target: u32| {
            closure
                .get_or_init(|| self.closure(file))
                .binary_search(&target)
                .is_ok()
        };
        let declared: Vec<u32> = self
            .declarations(site)
            .iter()
            .map(|declaration| declaration.file)
            .filter(|&declared| !in_closure(declared))
            .collect();
        let sees = |at: SymbolAt| {
            self.sees(file, at) || declared.iter().any(|&declared| self.sees(declared, at))
        };
        let reaches = |at: &SymbolAt| {
            in_closure(at.file)
                || declared
                    .iter()
                    .any(|&declared| self.reaches(declared, at.file))
        };
        let Some(written) = written else {
            if let Some(&member) = owned.iter().find(|&&at| sees(at)) {
                return Some(Twin::Member(member));
            }
            return owned.iter().copied().find(reaches).map(Twin::Member);
        };
        let in_view = kept(owned, |&at| sees(at));
        if !in_view.is_empty() {
            return self.twin(site, written, &in_view);
        }
        let in_reach = kept(owned, reaches);
        self.twin(site, written, &in_reach)
    }

    /// The receiver path as written where scopes tell namesake classes apart, as C++'s do.
    fn spelling(&self, path: Str) -> Option<&'g str> {
        self.conventions
            .scope_separator
            .map(|_| self.graph.strings.resolve(path))
    }

    /// The member `name` that the declarations `types` of one type inherit.
    fn inherited_member(&self, types: &[SymbolAt], name: Str) -> Result<Bound, UseMiss> {
        let mut searched: HashSet<SymbolAt, FixedState> = types.iter().copied().collect();
        match self.inherited(types, name, &mut searched) {
            Inherited::Member(at) => {
                let tiers = types.iter().map(|&ty| self.member_tier(ty, at));
                Ok((at, tiers.fold(confidence::SAME_FILE, u8::min)))
            }
            Inherited::Nothing => Err(UseMiss::Elsewhere),
            Inherited::Unknown => Err(UseMiss::Ambiguous),
        }
    }

    fn member_in(
        &self,
        file: u32,
        (owner, on_a_class): (Str, bool),
        name: Str,
    ) -> Option<SymbolAt> {
        let members = self
            .graph
            .in_file(self.named(name), file)
            .iter()
            .copied()
            .filter(|&at| self.graph.sym(at).owner == Some(owner));
        self.first_of_the_kind(on_a_class, members)
    }

    // constraint: a base reached twice, through two of its subclasses or a cycle of bases, was searched in full the
    // first time
    fn inherited(
        &self,
        types: &[SymbolAt],
        name: Str,
        searched: &mut HashSet<SymbolAt, FixedState>,
    ) -> Inherited {
        let parents_of = |&ty: &SymbolAt| {
            let parents = self.graph.file(ty.file).parents_of(ty.index).iter();
            parents.map(move |parent| (ty, parent))
        };
        for (ty, parent) in types.iter().flat_map(parents_of) {
            let mut bases = if self.reads_types_through_imports() {
                self.types_of_a_parent(ty, parent, derives)
            } else {
                let in_scope = self.parent_in_scope(ty, parent.written);
                Vec::from_iter(self.type_seen_from(ty, parent.written, in_scope))
            };
            if bases.is_empty() {
                return Inherited::Unknown;
            }
            bases.retain(|&base| searched.insert(base));
            if let Some(at) = bases.iter().find_map(|&base| self.declared_by(base, name)) {
                return Inherited::Member(at);
            }
            match self.inherited(&bases, name, searched) {
                Inherited::Nothing => {}
                found @ (Inherited::Member(_) | Inherited::Unknown) => return found,
            }
        }
        Inherited::Nothing
    }

    // constraint: a member keeps its owner's chain of names, which the qualified name of the type ends with
    fn declared_by(&self, ty: SymbolAt, name: Str) -> Option<SymbolAt> {
        let symbol = self.graph.sym(ty);
        let qualified = self.graph.strings.resolve(symbol.qualified_name);
        self.graph
            .in_file(self.named(name), ty.file)
            .iter()
            .copied()
            .find(|&at| {
                let member = self.graph.sym(at);
                (symbol.line..=symbol.end_line).contains(&member.line)
                    && member
                        .owner
                        .is_some_and(|owner| self.ends_chain(qualified, owner))
            })
    }

    // constraint: where a qualified name starts with the module that declares it, a receiver that ends that module's
    // name names the module, as `mod.LIMIT` names `pkg.mod.LIMIT` after `import mod`
    fn is_module_member(&self, at: SymbolAt, owner: Str) -> bool {
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        self.graph.sym(at).owner.is_none()
            && self.holder(at).is_none()
            && self
                .graph
                .enclosing_scope(at, separator)
                .is_some_and(|module| self.ends_chain(module, owner))
    }

    fn ends_chain(&self, qualified: &str, owner: Str) -> bool {
        let owner = self.graph.strings.resolve(owner);
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        qualified == owner
            || qualified
                .strip_suffix(owner)
                .is_some_and(|head| head.ends_with(separator))
    }

    fn class_around(&self, site: SymbolAt, owner: Str) -> Option<SymbolAt> {
        let line = self.graph.sym(site).line;
        self.types_named(site.file, owner).find(|&ty| {
            let symbol = self.graph.sym(ty);
            (symbol.line..=symbol.end_line).contains(&line)
        })
    }

    // constraint: a type is seen from `scope`'s file where it declares it, else from the one file of those it includes
    // that does and that no nearer namespace hides, else as the one type of the innermost namespace around `scope` that
    // the language's `NamespaceTypes` reads by qualified name, else from the one file of the directories it
    // dot-imports; where a script pastes its includes in, past `scope`'s file the type is the one that the files it
    // includes offer, else the files those reach in turn, else the type that the files including `scope`'s offer, each
    // its own before what it includes; two files that declare it at one of these steps leave it unseen
    pub(crate) fn type_seen_from(
        &self,
        scope: SymbolAt,
        written: Str,
        in_scope: impl Fn(SymbolAt) -> bool,
    ) -> Option<SymbolAt> {
        let file = scope.file;
        let around = self.declared_around(scope, written);
        let is_nearest = |&ty: &SymbolAt| {
            in_scope(ty)
                && around
                    .is_none_or(|(_, held)| self.qualified_name(ty) == self.qualified_name(held))
        };
        if let Some(ty) = self.types_named(file, written).find(is_nearest) {
            return Some(ty);
        }
        if self.conventions.include_reach == IncludeReach::Script {
            return self.type_pasted_into(file, written, in_scope);
        }
        if let Some(ty) = self.imported_type_of((scope, written), &in_scope).ok()? {
            return Some(ty);
        }
        let dirs = OnceCell::new();
        let dot_imported = |&ty: &SymbolAt| {
            (dirs.get_or_init(|| self.dot_imported_dirs(file)))
                .contains(&self.graph.file(ty.file).dir)
        };
        let named = (self.last_named(written).iter().copied())
            .filter(|&ty| self.is_type_spelled(ty, written) && in_scope(ty));
        let depth = |ty| self.namespace_depth(scope, ty, written);
        if self.conventions.namespace_types != NamespaceTypes::Directories
            && let Some(innermost) = named.clone().filter_map(depth).max()
        {
            let held = named.filter(|&ty| depth(ty) == Some(innermost));
            return only(held.clone()).or_else(|| only(held.filter(dot_imported)));
        }
        only(named.filter(dot_imported))
    }

    /// The type `written` names past `file`, in a language whose scripts paste their includes in.
    fn type_pasted_into(
        &self,
        file: u32,
        written: Str,
        in_scope: impl Fn(SymbolAt) -> bool,
    ) -> Option<SymbolAt> {
        let declared: Vec<SymbolAt> = (self.last_named(written))
            .chunk_by(|left, right| left.file == right.file)
            .filter_map(|named| {
                (named.iter().copied())
                    .find(|&ty| self.is_type_spelled(ty, written) && in_scope(ty))
            })
            .collect();
        if declared.is_empty() {
            return None;
        }
        let offered_to = |file: u32| {
            if let Some(&own) = declared.iter().find(|ty| ty.file == file) {
                return Scoped::One(own);
            }
            let includes = self.includes(file);
            let direct = one_of(declared.iter().filter(|ty| includes.contains(&ty.file)));
            if direct != Scoped::Nothing {
                return direct;
            }
            one_of(declared.iter().filter(|ty| self.reaches(file, ty.file)))
        };
        match offered_to(file) {
            Scoped::One(ty) => Some(ty),
            Scoped::Several => None,
            Scoped::Nothing => self.offered_by_includers(file, offered_to),
        }
    }

    // constraint: C# looks a name up in the namespace around it, then in what the using directives of that namespace's
    // declaration import, and so on outward, the directives of the compilation unit after the global namespace, C#
    // standard `basic-concepts.md`:1007-1020 and Roslyn `BinderFactory.BinderFactoryVisitor.cs`:925-932 and :1021;
    // test code is built apart, so its types hide none from code outside it
    /// Whether the type of the qualified name `class`, which `written` names in `included`, a file `scope`'s file
    /// includes, is hidden behind another of a namespace nearer to `scope` than the using directive that imports it.
    fn is_hidden(
        &self,
        scope: SymbolAt,
        written: Str,
        (class, included): (Option<&str>, u32),
    ) -> bool {
        self.declared_around(scope, written)
            .is_some_and(|(depth, held)| {
                Some(self.qualified_name(held)) != class
                    && self.directive_depth(scope, (class, included)) <= depth
            })
    }

    /// Under [`NamespaceTypes::Enclosing`], a type that `written` names in the innermost namespace or type around
    /// `scope` that declares one, after the length of that namespace's name; `None` where none around it does.
    fn declared_around(&self, scope: SymbolAt, written: Str) -> Option<(usize, SymbolAt)> {
        if self.conventions.namespace_types != NamespaceTypes::Enclosing {
            return None;
        }
        let in_test = self.graph.flags(scope).is_test();
        (self.last_named(written).iter().copied())
            .filter(|&ty| in_test || !self.graph.flags(ty).is_test())
            .filter(|&ty| self.is_type_spelled(ty, written))
            .filter_map(|ty| Some((self.namespace_depth(scope, ty, written)?, ty)))
            .max_by_key(|&(depth, _)| depth)
    }

    // constraint: C# looks a base up as any other type name, from the scope around the class that writes it, standard
    // `basic-concepts.md`:1007-1020
    /// The name of `parent`, which `child` writes, and whether it is written from the root: under
    /// [`NamespaceTypes::Enclosing`], where a using directive or a namespace around `child` brings a type of the name,
    /// the qualified name of that type.
    pub(crate) fn parent_from_root(&self, child: SymbolAt, parent: &Parent) -> (Str, bool) {
        if parent.written_from_root || self.conventions.namespace_types != NamespaceTypes::Enclosing
        {
            return (parent.written, parent.written_from_root);
        }
        let imported = self.imported_type_of((child, parent.written), |_| true);
        let held = || Some(self.declared_around(child, parent.written)?.1);
        (imported.ok().flatten().or_else(held)).map_or((parent.written, false), |ty| {
            (self.graph.sym(ty).qualified_name, true)
        })
    }

    /// The type of a file that `scope`'s includes that `written` names there, as [`Self::nearest_import`] picks it.
    fn imported_type_of(
        &self,
        (scope, written): (SymbolAt, Str),
        in_scope: impl Fn(SymbolAt) -> bool,
    ) -> Result<Option<SymbolAt>, UseMiss> {
        let (includes, named) = (self.includes(scope.file), self.last_named(written));
        let declared = includes.iter().filter_map(|&included| {
            let mut types = self.graph.in_file(named, included).iter().copied();
            types.find(|&ty| self.is_type_spelled(ty, written) && in_scope(ty))
        });
        self.nearest_import((scope, written), declared, |ty| {
            Some(self.qualified_name(ty))
        })
    }

    /// The one of `declared`, definitions of files `scope`'s file includes, each of the class `written` names whose
    /// qualified name `class_of` gives, that no nearer namespace hides and that the import nearest to `scope` brings
    /// in, `None` where there is none, or [`UseMiss::Ambiguous`] where several are as near.
    fn nearest_import(
        &self,
        (scope, written): (SymbolAt, Str),
        declared: impl Iterator<Item = SymbolAt>,
        class_of: impl Fn(SymbolAt) -> Option<&'g str>,
    ) -> Result<Option<SymbolAt>, UseMiss> {
        let mut declared =
            declared.filter(|&at| !self.is_hidden(scope, written, (class_of(at), at.file)));
        let Some(first) = declared.next() else {
            return Ok(None);
        };
        let Some(second) = declared.next() else {
            return Ok(Some(first));
        };
        if self.conventions.namespace_types != NamespaceTypes::Enclosing {
            return Err(UseMiss::Ambiguous);
        }
        let depth = |at: SymbolAt| self.directive_depth(scope, (class_of(at), at.file));
        let (mut nearest, mut deepest, mut is_tied) = (first, depth(first), false);
        for at in std::iter::once(second).chain(declared) {
            let depth = depth(at);
            match depth.cmp(&deepest) {
                Ordering::Greater => (nearest, deepest, is_tied) = (at, depth, false),
                Ordering::Equal => is_tied = true,
                Ordering::Less => {}
            }
        }
        if is_tied {
            return Err(UseMiss::Ambiguous);
        }
        Ok(Some(nearest))
    }

    /// The length of the innermost namespace around `scope` whose declaration holds a using directive that imports the
    /// type of the qualified name `class` in the file `included`, by its directory or by the type around it, and 0
    /// where only the compilation unit's do.
    fn directive_depth(&self, scope: SymbolAt, (class, included): (Option<&str>, u32)) -> usize {
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        let around = (self.graph.enclosing_scope(scope, separator)).unwrap_or_default();
        let dir = self.graph.file(included).dir;
        let outer = (class.and_then(|class| class.rsplit_once(separator)))
            .and_then(|(outer, _)| self.graph.strings.get(outer));
        (self.graph.file(scope.file).bindings.iter())
            .filter(|binding| (binding.target_dir).is_some_and(|to| to == dir || Some(to) == outer))
            .map(|binding| self.graph.strings.resolve(binding.last_segment))
            .filter(|namespace| encloses(namespace, around, separator))
            .map(str::len)
            .max()
            .unwrap_or(0)
    }

    /// The length of the namespace around `scope` that holds `ty` as `written` names it, its qualified name that
    /// namespace's joined to `written`, where the language's [`NamespaceTypes`] lets `scope` see it.
    fn namespace_depth(&self, scope: SymbolAt, ty: SymbolAt, written: Str) -> Option<usize> {
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        let strings = &self.graph.strings;
        let written = strings.resolve(written);
        let namespace = match strings
            .resolve(self.graph.sym(ty).qualified_name)
            .strip_suffix(written)?
        {
            "" => "",
            head => head.strip_suffix(separator)?,
        };
        let around = self
            .graph
            .enclosing_scope(scope, separator)
            .unwrap_or_default();
        let floor = match self.conventions.namespace_types {
            NamespaceTypes::Enclosing => 0,
            NamespaceTypes::Package => (self.graph.file(scope.file).package)
                .map_or(0, |package| strings.resolve(package).len()),
            _ => return None,
        };
        let from_root = namespace.is_empty() && written.contains(separator);
        (encloses(namespace, around, separator) && (namespace.len() >= floor || from_root))
            .then_some(namespace.len())
    }

    fn is_type_spelled(&self, ty: SymbolAt, written: Str) -> bool {
        derives(self.graph.sym(ty).kind) && self.spells_chain(ty, written)
    }

    fn types_named(&self, file: u32, written: Str) -> impl Iterator<Item = SymbolAt> + '_ {
        self.graph
            .in_file(self.last_named(written), file)
            .iter()
            .copied()
            .filter(move |&ty| self.is_type_spelled(ty, written))
    }

    /// The innermost function around `child` that holds a definition local to it whose qualified name ends with the
    /// chain `written`, a parent `child` writes, spells.
    pub(crate) fn parent_scope(&self, child: SymbolAt, written: Str) -> Option<SymbolAt> {
        let named = self
            .graph
            .in_file(self.last_named(written), child.file)
            .iter()
            .copied();
        self.innermost_local_scope(child, named.filter(|&at| self.spells_chain(at, written)))
    }

    pub(crate) fn last_named(&self, written: Str) -> &'g [SymbolAt] {
        let strings = &self.graph.strings;
        let chain = strings.resolve(written);
        let separator = self.conventions.owner_chain_separator.unwrap_or(".");
        match chain.rsplit_once(separator) {
            Some((_, last)) => strings.get(last).map_or(&[][..], |last| self.named(last)),
            None => self.named(written),
        }
    }

    pub(crate) fn spells_chain(&self, at: SymbolAt, written: Str) -> bool {
        let qualified = self
            .graph
            .strings
            .resolve(self.graph.sym(at).qualified_name);
        self.ends_chain(qualified, written)
    }
}

fn one_of<'t>(mut types: impl Iterator<Item = &'t SymbolAt>) -> Scoped {
    match (types.next(), types.next()) {
        (None, _) => Scoped::Nothing,
        (Some(&ty), None) => Scoped::One(ty),
        (Some(_), Some(_)) => Scoped::Several,
    }
}

/// Whether `namespace` is the global one, `around` itself or a namespace around it.
fn encloses(namespace: &str, around: &str, separator: &str) -> bool {
    namespace.is_empty()
        || (around.strip_prefix(namespace))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(separator))
}

/// Whether a chain is a bare name a member's body reads and does not declare, `.lock` or `->lock`, which may name a
/// field of the caller's class or a namespace's value.
fn is_a_bare_name((root, links): (&str, &str)) -> bool {
    let link = links
        .strip_prefix("->")
        .or_else(|| links.strip_prefix('.'))
        .unwrap_or(links);
    root.is_empty() && !link.contains(['.', '-', '['])
}
