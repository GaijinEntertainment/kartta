//! The methods that override or implement a method: [`Graph::overrides`].

use foldhash::fast::FixedState;
use hashbrown::{HashMap, HashSet};

use kartta_lang::{Implements, SymbolKind};

use crate::dispatch::implementations_of_each;
use crate::graph::{Candidate, Definition, Graph, QUALIFIER_SEPARATORS, Selector, distinct};
use crate::implementations::Types;
use crate::stored::SymbolAt;

/// A method that a call bound to the method asked about may run in its place: one of its name that overrides or
/// implements it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Override<'g> {
    /// The overriding or implementing method.
    pub symbol: Definition<'g>,
    /// How many parents away from the type of the method asked about its own type is, as [`Graph::implementations`]
    /// walks them: 1 names that type as a parent, or implements it by its method set.
    pub depth: u32,
}

/// The methods that override or implement one method, and what the query left out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Overrides<'g> {
    /// The method the name selects.
    pub root: Definition<'g>,
    /// The type whose body declares it, where the graph finds one.
    pub owner: Option<Definition<'g>>,
    /// The other methods the name selects, whose overrides these are not.
    pub passed_over: usize,
    /// The most overridden of those, the most overrides first, then in path order, at most the selector's
    /// [`candidate_limit`](crate::Selector::candidate_limit).
    pub candidates: Vec<Candidate<'g>>,
    /// The overrides, each once, nearest first, then in path order, at most the query's limit.
    pub found: Vec<Override<'g>>,
    /// The overrides within the depth bound, before the limit.
    pub total: usize,
    /// The overrides whose type lies past the depth bound.
    pub deeper: usize,
}

impl Graph {
    /// The methods that override or implement the method `name` selects, of the types up to `depth` parents below its
    /// own, at most `limit` of them, or `None` when the name selects no method.
    ///
    /// A method overrides or implements another where a call bound to that other may run it in its place, as
    /// [`Graph::callers`] reads a method's parents: a method of its name that a type its own type implements, extends
    /// or includes declares, read by the rule [`Conventions::implements`](kartta_lang::Conventions::implements) names
    /// for its language. A constructor overrides nothing. An override's depth is that of its type below the method's
    /// own, as [`Graph::implementations`] walks the types below one, a Go type that implements an interface by its
    /// method set one parent away.
    ///
    /// A name selects among the methods as [`Graph::definitions`] does: those whose qualified name it is, else those of
    /// that bare name, else the one method a qualified name ends with at a separator; of several, the one the most
    /// methods override, the first in path order on a tie. A path prefix and a line narrow them as [`Graph::callers`]
    /// describes, and a declaration and the definition it links to are one method. Every override within `depth` is
    /// found before `limit` applies, so the limit bounds the answer, not the work, and `total` counts them all.
    #[must_use]
    pub fn overrides<'s>(
        &self,
        name: impl Into<Selector<'s>>,
        depth: u32,
        limit: usize,
    ) -> Option<Overrides<'_>> {
        let selector = name.into();
        let types = Types::new(self);
        let selected = selected_methods(&types, selector);
        let mut by_parent: HashMap<SymbolAt, Vec<SymbolAt>, FixedState> = HashMap::default();
        for (method, dispatching) in implementations_of_each(&types, &types.cascade, &selected) {
            for parent in dispatching.parents {
                by_parent.entry(parent).or_default().push(method);
            }
        }
        let count = |at: SymbolAt| by_parent.get(&at).map_or(0, Vec::len);
        let (&first, others) = selected.split_first()?;
        let root =
            (others.iter().copied()).fold(
                first,
                |best, at| if count(at) > count(best) { at } else { best },
            );
        let ranked = (selected.iter().copied())
            .filter(|&at| at != root)
            .map(|at| (at, count(at)))
            .collect();
        let candidates = self.candidates(ranked, selector.candidate_limit);
        let owner = types.cascade.class_of(root);
        let methods = by_parent.remove(&root).unwrap_or_default();
        let mut placed: Vec<(SymbolAt, u32)> = if matches!(
            types.cascade.conventions.implements,
            Implements::MethodSets(_)
        ) {
            (methods.iter().map(|&method| (method, 1)))
                .filter(|_| depth > 0)
                .collect()
        } else {
            let classes: HashSet<SymbolAt, FixedState> = (methods.iter())
                .filter_map(|&method| types.cascade.class_of(method))
                .collect();
            let depths = owner.map_or_else(HashMap::default, |owner| {
                depths_below(&types, owner, &classes, depth)
            });
            (methods.iter().copied())
                .filter_map(|method| {
                    let class = types.cascade.class_of(method)?;
                    Some((method, *depths.get(&class)?))
                })
                .collect()
        };
        placed.sort_unstable_by_key(|&(method, depth)| (depth, self.order_of(method)));
        let total = placed.len();
        Some(Overrides {
            root: self.definition_at(root),
            owner: owner.map(|owner| self.definition_at(owner)),
            passed_over: selected.len() - 1,
            candidates,
            found: (placed.into_iter().take(limit))
                .map(|(method, depth)| Override {
                    symbol: self.definition_at(method),
                    depth,
                })
                .collect(),
            total,
            deeper: methods.len() - total,
        })
    }
}

/// The methods `selector` selects, each as [`Cascade::canonical`](crate::resolve::Cascade::canonical) reads it, in path
/// order: those whose qualified name it is, else those of its bare name, else the one a qualified name ends with.
fn selected_methods(types: &Types<'_>, selector: Selector<'_>) -> Vec<SymbolAt> {
    let graph = types.graph;
    let cascade = &types.cascade;
    let is_selectable =
        |at: &SymbolAt| graph.sym(*at).kind == SymbolKind::Method && graph.is_within(*at, selector);
    let in_order = |found: Vec<SymbolAt>| {
        let mut found = distinct(found.into_iter().map(|at| cascade.canonical(at)));
        found.sort_unstable_by_key(|&at| graph.order_of(at));
        found
    };
    if let Some(key) = graph.strings.get(selector.name) {
        let qualified: Vec<SymbolAt> = cascade.qualified_as(key).filter(is_selectable).collect();
        if !qualified.is_empty() {
            return in_order(qualified);
        }
        let named: Vec<SymbolAt> = (graph.named(key).iter().copied())
            .filter(is_selectable)
            .collect();
        if !named.is_empty() {
            return in_order(named);
        }
    }
    if !selector.name.contains(QUALIFIER_SEPARATORS) {
        return Vec::new();
    }
    let suffixed = in_order(
        graph
            .selected(selector.name)
            .filter(is_selectable)
            .collect(),
    );
    if suffixed.len() == 1 {
        suffixed
    } else {
        Vec::new()
    }
}

/// How many parents below `owner` each of `wanted` is, up to `depth`, as [`Graph::implementations`] walks the types
/// below one, each part of a type found at the depth of the type; a type the walk does not reach is left out.
fn depths_below(
    types: &Types<'_>,
    owner: SymbolAt,
    wanted: &HashSet<SymbolAt, FixedState>,
    depth: u32,
) -> HashMap<SymbolAt, u32, FixedState> {
    let mut found: HashMap<SymbolAt, u32, FixedState> = HashMap::default();
    let mut visited: HashSet<SymbolAt, FixedState> = HashSet::default();
    visited.insert(owner);
    let mut level = vec![owner];
    for at_depth in 1..=depth {
        if level.is_empty() || found.len() == wanted.len() {
            break;
        }
        let mut next: Vec<SymbolAt> = (level.iter())
            .flat_map(|&ty| types.implementors_of(ty))
            .collect();
        next.retain(|&at| visited.insert(at));
        let parts = (next.iter()).flat_map(|&at| types.cascade.parts(at));
        found.extend(
            parts
                .filter(|at| wanted.contains(at))
                .map(|at| (at, at_depth)),
        );
        level = next;
    }
    found
}
