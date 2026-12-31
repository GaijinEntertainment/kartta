use std::collections::HashMap;

use kartta_lang::{Access, RawExtraction, Receiver, SymbolId, SymbolKind};
use tree_sitter::Node;

use super::last_name;

/// What the expression a call or a member access is written on spells of its type, before the walk has seen the
/// whole file.
pub(crate) enum Spelled {
    This,
    Base,
    /// A type, as written.
    Type(String),
    /// A field or a property of the site's type or of a type around it, by its name, else one a base class declares.
    Field(String),
    /// A field or a property of the site's type's base, by its name, written on `base`.
    BaseField(String),
    /// A simple name in upper case no local declares: a field or a property of the site's type or of a type around it
    /// where one declares it, else a type.
    Named(String),
    /// A value of a type the walk cannot name.
    Value,
}

/// A call or a use whose receiver waits for the whole file: its index among the calls, or among the uses where the
/// flag is set, the symbols of the types around its site, innermost first, and what it is written on.
pub(crate) type Pending = (usize, bool, Vec<SymbolId>, Spelled);

/// What a using alias stands for.
#[derive(Clone)]
pub(super) struct Alias {
    /// The type or the namespace the directive names, as written, or what that name stands for where it is an alias.
    pub(super) target: String,
    /// The class a value of that type is of, qualified as written and followed by its last name's type arguments, or
    /// `target` where a receiver names none.
    pub(super) class: String,
    /// The type, as [`crate::arguments::whole`] writes it.
    pub(super) ty: String,
}

/// The names a C# file gives types and their members, which its calls and uses are read through once the walk has
/// seen the whole file.
#[derive(Default)]
pub(crate) struct Names<'t> {
    /// What each alias of a using directive stands for, by the alias.
    aliases: HashMap<String, Alias>,
    /// The type each field and property is declared as, as written and as its node, by its own name, by the qualified
    /// name of its type.
    fields: HashMap<String, HashMap<String, (String, Node<'t>)>>,
}

impl<'t> Names<'t> {
    // constraint: a using alias is in scope in the directives of the namespaces inside its own, C# standard
    // `namespaces.md` 14.6.2, which the walk reaches after it
    /// Takes the using alias `alias` for what its directive writes, or for what the target of that stands for where it
    /// is an alias itself.
    pub(super) fn alias(&mut self, alias: String, written: Alias) {
        let read = (self.aliases.get(&written.target).cloned()).unwrap_or(written);
        self.aliases.insert(alias, read);
    }

    pub(crate) fn has_aliases(&self) -> bool {
        !self.aliases.is_empty()
    }

    /// The type or namespace the using alias `alias` stands for.
    pub(crate) fn aliased(&self, alias: &str) -> Option<&str> {
        self.aliases.get(alias).map(|alias| alias.target.as_str())
    }

    /// The type the using alias `alias` stands for, as [`crate::arguments::whole`] writes it.
    pub(crate) fn aliased_type(&self, alias: &str) -> Option<&str> {
        self.aliases.get(alias).map(|alias| alias.ty.as_str())
    }

    pub(crate) fn declare_field(
        &mut self,
        owner: &str,
        name: &str,
        (written, ty): (&str, Node<'t>),
    ) {
        self.fields
            .entry(owner.to_owned())
            .or_default()
            .insert(name.to_owned(), (written.to_owned(), ty));
    }

    /// The node of the type the type `owner` declares its field or property `name` as.
    pub(crate) fn member_type(&self, owner: &str, name: &str) -> Option<Node<'t>> {
        self.fields.get(owner)?.get(name).map(|&(_, ty)| ty)
    }

    /// The type the type `owner` declares its field or property `name` as.
    fn declared_field(&self, owner: &str, name: &str) -> Option<&str> {
        self.fields
            .get(owner)?
            .get(name)
            .map(|(written, _)| written.as_str())
    }

    // constraint: a using alias stands for the type or the namespace it names, C# standard `namespaces.md` 14.6.2
    /// The type `written` names, with an alias its first name spells read as what it stands for: `Fx.Models.User` for
    /// `Models.User` under `using Models = Fx.Models;`.
    pub(crate) fn type_named(&self, written: &str) -> String {
        let (first, rest) = written.split_once('.').unwrap_or((written, ""));
        match (self.aliases.get(first), rest) {
            (Some(Alias { target, .. }), "") => target.clone(),
            (Some(Alias { target, .. }), rest) => format!("{target}.{rest}"),
            (None, _) => written.to_owned(),
        }
    }

    /// The class a receiver names for the type `written`, or for the type it stands for where it is an alias: its last
    /// name, the owner name of its members, followed by the type arguments it ends in.
    fn receiver(&self, written: &str) -> String {
        let class = (self.aliases.get(without_arguments(written)))
            .map_or(written, |alias| alias.class.as_str());
        let (class, arguments) = class.split_at(without_arguments(class).len());
        last_name(class).to_owned() + arguments
    }

    /// The type `written`, its qualifier kept, with an alias its first name spells read as the type it stands for,
    /// without the type arguments they end in.
    fn path(&self, written: &str) -> String {
        let written = without_arguments(written);
        let (first, rest) = written.split_once('.').unwrap_or((written, ""));
        let Some(alias) = self.aliases.get(first) else {
            return written.to_owned();
        };
        let class = without_arguments(&alias.class);
        if rest.is_empty() {
            class.to_owned()
        } else {
            format!("{class}.{rest}")
        }
    }
}

/// What a file declares, read once the walk has seen all of it.
struct Declared<'w> {
    raw: &'w RawExtraction,
    names: &'w Names<'w>,
}

impl Declared<'_> {
    // constraint: a qualified type name names the type its qualifier holds, C# standard `basic-concepts.md`:1031-1035,
    // and the graph looks the receiver of a use up as a type name, so a use keeps the qualifier a call drops
    /// The class a value of the type `written` is of, as the receiver of a use or of a call spells it.
    fn class(&self, is_use: bool, written: &str) -> String {
        if is_use {
            self.names.path(written)
        } else {
            self.names.receiver(written)
        }
    }

    /// The class of the field or the property `name` as the innermost of `owners` that declares one declares it.
    fn field_class(&self, is_use: bool, owners: &[SymbolId], name: &str) -> Option<String> {
        owners.iter().find_map(|&SymbolId(owner)| {
            let owner = &self.raw.symbols[owner as usize].qualified_name;
            self.names
                .declared_field(owner, name)
                .map(|written| self.class(is_use, written))
        })
    }

    // constraint: a simple name a member access is written on names a local or a parameter, else a member of a type
    // around it, its inherited members among them, else a type, C# standard `expressions.md` 12.8.4
    /// The receiver of the call or the use that `spelled` spells, with `owners` the types around its site.
    fn receiver(&self, is_use: bool, owners: &[SymbolId], spelled: Spelled) -> Option<String> {
        match spelled {
            Spelled::Type(written) => Some(self.class(is_use, &written)),
            Spelled::Named(name) => self
                .field_class(is_use, owners, &name)
                .or_else(|| Some(self.class(is_use, &name))),
            Spelled::Field(name) => self
                .field_class(is_use, owners, &name)
                .or_else(|| (!is_use).then(|| format!("->{name}"))),
            // constraint: `base.f` is the member `f` of the base class, C# standard `expressions.md` 12.8.15, which the
            // graph reaches through the members the site's type inherits unless that type declares one that hides it
            Spelled::BaseField(name) => {
                let hidden = self.field_class(is_use, &owners[..owners.len().min(1)], &name);
                (hidden.is_none() && !is_use).then(|| format!("->{name}"))
            }
            Spelled::This | Spelled::Base | Spelled::Value => None,
        }
    }
}

/// The extraction `raw`, each parent, field class and receiver the walk held back read now that every field of the
/// file is known: `parents` the types each type declaration derives from, as written, and `pending` the calls and
/// uses whose receiver waits.
pub(crate) fn finish(
    mut raw: RawExtraction,
    names: &Names<'_>,
    parents: Vec<(SymbolId, Vec<String>)>,
    pending: Vec<Pending>,
) -> RawExtraction {
    for (SymbolId(at), written) in parents {
        raw.symbols[at as usize].parents = written
            .iter()
            .map(|written| names.type_named(written))
            .collect();
    }
    for symbol in &mut raw.symbols {
        if symbol.kind != SymbolKind::Field {
            continue;
        }
        let Some((owner, name)) = symbol.qualified_name.rsplit_once('.') else {
            continue;
        };
        if let Some(written) = names.declared_field(owner, name) {
            let mut class = names.receiver(written);
            class.truncate(without_arguments(&class).len());
            symbol.value_types = vec![class];
        }
    }
    for (at, is_use, owners, spelled) in pending {
        let receiver = Declared { raw: &raw, names }.receiver(is_use, &owners, spelled);
        if is_use {
            raw.uses[at].receiver = Receiver::Path(receiver.unwrap_or_default());
        } else {
            raw.calls[at].receiver = Some(receiver.unwrap_or_default());
        }
    }
    // constraint: a name in a type's place names a type or a namespace, never a field or a property, C# standard
    // `basic-concepts.md` 7.7, so a type named as a member of a type around its site is outside the graph's reach
    let symbols = &raw.symbols;
    // constraint: a simple name that a field or a property of a type around it declares names that member, C# standard
    // `expressions.md` 12.8.4, as `this.` and a name does one of the caller's class, 12.8.7, and invoking it runs the
    // delegate it holds, 12.8.10.4, not a method
    raw.calls.retain(|call| {
        let site = &symbols[call.site_of.0 as usize].qualified_name;
        !call.calls_a_method
            || match call.receiver.as_deref() {
                None => !names_a_member_around(names, site, &call.callee),
                Some("this") => site
                    .rsplit_once('.')
                    .is_none_or(|(own, _)| names.declared_field(own, &call.callee).is_none()),
                Some(_) => true,
            }
    });
    raw.uses.retain(|site| {
        site.access != Access::Type
            || site.receiver != Receiver::Bare
            || !names_a_member_around(
                names,
                &symbols[site.site_of.0 as usize].qualified_name,
                &site.name,
            )
    });
    raw
}

/// The class `written` names, without the type arguments it ends in.
fn without_arguments(written: &str) -> &str {
    written.split_once('<').map_or(written, |(class, _)| class)
}

/// Whether a type around the symbol `qualified` declares a field or a property `name`.
fn names_a_member_around(names: &Names<'_>, qualified: &str, name: &str) -> bool {
    let mut owner = qualified;
    while let Some((around, _)) = owner.rsplit_once('.') {
        if names.declared_field(around, name).is_some() {
            return true;
        }
        owner = around;
    }
    false
}
