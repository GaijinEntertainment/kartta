//! The overload a C++ bare call's builtin arithmetic arguments match exactly, among the namesakes its file reaches.

use kartta_lang::scalar::{Parameter, Scalar, ScalarCall, parse_parameters};
use kartta_lang::{CallableRole, ScalarOverloads, SymbolKind};

use crate::resolve::{Call, Cascade};
use crate::stored::SymbolAt;
use crate::strings::Str;

/// How a function's parameters take a call's arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Each argument's type is its parameter's, a template's parameter deduced alike for each: a template's when it
    /// deduces one.
    Exact { template: bool },
    /// The function may take the arguments through a conversion, or cannot take them.
    Worse,
    /// A parameter's type is one the graph cannot tell from an exact match.
    Unknown,
}

impl Cascade<'_> {
    // constraint: an exact match of every argument outranks a conversion of any, and a non-template outranks a
    // template's specialization that matches as well (C++ draft `source/overloading.tex`:1876, :1923 and :3022, at
    // `d4d6f381`), so of the free functions a bare call finds by its name, one that takes each argument's builtin type
    // as it is answers the call where no other does; a member of the caller's class or of a base hides them all, an
    // unqualified search stops at the nearest namespace that declares the name (`source/basic.tex`:2027), and a type
    // the graph cannot tell from a builtin, a namesake that is no function, or a second exact match leaves the call
    // ambiguous
    /// The function that an ambiguous bare call's arguments, each of a builtin arithmetic type, match exactly among the
    /// free functions of its name in the files its file reaches and the nearest namespace the call finds its name in.
    pub(crate) fn exact_scalar_overload(&self, call: &Call) -> Option<SymbolAt> {
        if self.conventions.scalar_overloads != ScalarOverloads::Exact || call.receiver.is_some() {
            return None;
        }
        let scalar_call = ScalarCall::parse(self.graph.strings.resolve(call.argument_types?))?;
        let found = self.found_free_functions(call, &scalar_call)?;
        let nearest = found.iter().map(|&(_, depth)| depth).max()?;
        let mut exact: [Vec<(SymbolAt, Str, Str)>; 2] = [Vec::new(), Vec::new()];
        for (at, _) in found.into_iter().filter(|&(_, depth)| depth == nearest) {
            let symbol = self.graph.sym(at);
            if symbol.kind != SymbolKind::Function {
                return None;
            }
            let types = self.graph.file(at.file).parameter_types(at.index)?;
            let parameters = parse_parameters(self.graph.strings.resolve(types))?;
            match self.fit(&scalar_call.arguments, &parameters) {
                Fit::Exact { template } => {
                    exact[usize::from(template)].push((at, symbol.qualified_name, types));
                }
                Fit::Worse => {}
                Fit::Unknown => return None,
            }
        }
        exact
            .into_iter()
            .find(|found| !found.is_empty())
            .and_then(|found| self.one_function(&found))
    }

    /// The definitions of a bare call's name that no class owns, in the files its file reaches, each with the depth of
    /// the namespace an unqualified search from the call finds it in; `None` where a member of the caller's class or
    /// of a base has the name.
    fn found_free_functions(
        &self,
        call: &Call,
        scalar_call: &ScalarCall<'_>,
    ) -> Option<Vec<(SymbolAt, usize)>> {
        let caller_file = self.graph.file(call.file);
        let caller_owner =
            (caller_file.symbols.get(call.caller as usize)).and_then(|caller| caller.owner);
        if caller_owner.is_some_and(|own| self.derives_from_a_type_not_held(own)) {
            return None;
        }
        let mut found = Vec::new();
        for &at in self.named(call.callee) {
            if at.file != call.file && !self.reaches(call.file, at.file) {
                continue;
            }
            let symbol = self.graph.sym(at);
            if symbol.owner.is_some_and(|owner| {
                caller_owner.is_some_and(|own| self.owner_derives_from(own, owner))
            }) {
                return None;
            }
            if symbol.owner.is_some() {
                continue;
            }
            let qualified = self.graph.strings.resolve(symbol.qualified_name);
            let namespace = qualified.rsplit_once("::").map_or("", |(scope, _)| scope);
            if let Some(depth) = scalar_call.found_at(namespace) {
                found.push((at, depth));
            }
        }
        Some(found)
    }

    // constraint: a function is viable only where each argument converts to its parameter (C++ draft
    // `source/overloading.tex:1835`, [over.match.viable]); no standard conversion makes an enumeration of an
    // arithmetic value (`source/expressions.tex:999`, [conv.integral]), and only a converting constructor makes a class
    // of one (`source/overloading.tex:1064`, [over.match.copy])
    /// Whether a function of `parameters` may take a call whose arguments' builtin arithmetic types it records: not
    /// where it takes another count of them, or where an argument meets a parameter of an enumeration or of a class
    /// the graph holds no constructor of; it may where the call records none.
    pub(crate) fn may_take_scalar_arguments(
        &self,
        call: &Call,
        parameters: &[(Parameter<'_>, bool)],
    ) -> bool {
        let Some(scalar_call) = (call.argument_types)
            .and_then(|types| ScalarCall::parse(self.graph.strings.resolve(types)))
        else {
            return true;
        };
        let count = scalar_call.arguments.len();
        let Some(trailing) = parameters.get(count..) else {
            return false;
        };
        trailing.iter().all(|&(_, defaulted)| defaulted)
            && parameters.iter().take(count).all(|&(parameter, _)| {
                !matches!(parameter, Parameter::Named(written) if self.takes_no_arithmetic_value(written))
            })
    }

    /// Whether the graph holds a type of the last name `written` spells, and each such type is an enumeration, or a
    /// class or a struct of no constructor the graph holds.
    fn takes_no_arithmetic_value(&self, written: &str) -> bool {
        let last = written.rsplit("::").next().unwrap_or(written);
        let Some(name) = self.graph.strings.get(last) else {
            return false;
        };
        let named = self.named(name);
        let constructed = named
            .iter()
            .any(|&at| self.is_a_constructor(self.graph.sym(at)));
        let mut types = named
            .iter()
            .map(|&at| self.graph.sym(at).kind)
            .filter(|kind| kind.is_type())
            .peekable();
        types.peek().is_some()
            && types.all(|kind| match kind {
                SymbolKind::Enum => true,
                SymbolKind::Class | SymbolKind::Struct => !constructed,
                _ => false,
            })
    }

    // constraint: the graph holds no system header, so an include of one may reach a project's stand-in of the same
    // path, and two definitions of one signature in files apart are as likely each a stand-in for a function the graph
    // does not hold, as `close(int)` in a Windows shim and in a client library are, as one function's branches
    /// The one function `found` holds: its one entry, or where every entry has the same qualified name and parameters,
    /// the first that only declares it, as a prototype beside each platform's definition does.
    fn one_function(&self, found: &[(SymbolAt, Str, Str)]) -> Option<SymbolAt> {
        let &(only, qualified, types) = found.first()?;
        if found.len() == 1 {
            return Some(only);
        }
        if found.iter().any(|&(_, other_qualified, other_types)| {
            (other_qualified, other_types) != (qualified, types)
        }) {
            return None;
        }
        found.iter().map(|&(at, _, _)| at).find(|&at| {
            (self.graph.file(at.file).callable(at.index))
                .is_some_and(|callable| callable.role == CallableRole::Declaration)
        })
    }

    fn fit(&self, arguments: &[Scalar], parameters: &[(Parameter<'_>, bool)]) -> Fit {
        let Some(trailing) = parameters.get(arguments.len()..) else {
            return Fit::Worse;
        };
        if trailing.iter().any(|&(_, defaulted)| !defaulted) {
            return Fit::Worse;
        }
        if trailing
            .iter()
            .any(|&(parameter, _)| matches!(parameter, Parameter::Template(_)))
        {
            return Fit::Unknown;
        }
        let mut exact = true;
        let mut template = false;
        for (&argument, &(parameter, _)) in arguments.iter().zip(parameters) {
            match parameter {
                Parameter::Scalar(scalar) => exact &= scalar == argument,
                Parameter::Template(_) => template = true,
                Parameter::Named(name) if self.names_only_classes(name) => exact = false,
                _ => return Fit::Unknown,
            }
        }
        if exact && deduces_alike(arguments, parameters) {
            Fit::Exact { template }
        } else {
            Fit::Worse
        }
    }

    /// Whether every definition of the type `written` names by its last name is a class, a struct or an enum, none of
    /// which a builtin arithmetic argument matches exactly; an alias, a macro or a type the graph does not hold may
    /// name a builtin.
    fn names_only_classes(&self, written: &str) -> bool {
        let last = written.rsplit("::").next().unwrap_or(written);
        let Some(name) = self.graph.strings.get(last) else {
            return false;
        };
        let named = self.named(name);
        named.iter().any(|&at| self.graph.sym(at).kind.is_type())
            && named.iter().all(|&at| {
                let kind = self.graph.sym(at).kind;
                !kind.is_type()
                    || matches!(
                        kind,
                        SymbolKind::Class | SymbolKind::Struct | SymbolKind::Enum
                    )
            })
    }
}

/// Whether each template parameter that several arguments deduce is deduced as one type by all of them; where it is
/// not, deduction fails and the template takes no such call.
fn deduces_alike(arguments: &[Scalar], parameters: &[(Parameter<'_>, bool)]) -> bool {
    let deduced = || {
        arguments.iter().zip(parameters).filter_map(
            |(&argument, &(parameter, _))| match parameter {
                Parameter::Template(index) => Some((index, argument)),
                _ => None,
            },
        )
    };
    deduced().all(|(index, argument)| {
        deduced()
            .find(|&(other, _)| other == index)
            .is_some_and(|(_, first)| first == argument)
    })
}
