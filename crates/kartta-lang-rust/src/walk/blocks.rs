use std::collections::HashMap;
use std::ops::Range;

use kartta_lang::tree::text;
use kartta_lang::{LocalCall, SymbolId, SymbolKind};
use tree_sitter::Node;

use super::Emitter;
use super::imports::names_a_type;

// constraint: an item a function body declares is in scope in its whole block, and a `macro_rules!` only after its
// definition; an item is keyed by the inline module around it, because a
// module is a scope of its own
pub(super) struct BlockItem {
    scope: Range<usize>,
    module: Option<usize>,
    kind: BlockItemKind,
}

#[derive(Clone, Copy)]
enum BlockItemKind {
    Value(SymbolId),
    Macro(SymbolId),
    Module(usize),
    Import(usize),
}

pub(super) struct BlockCall {
    index: usize,
    at: usize,
    module: Option<usize>,
    form: CallForm,
}

pub(super) enum CallForm {
    Plain,
    Macro,
    Path(Vec<PathSegment>),
}

pub(super) enum PathSegment {
    Name(String),
    SelfModule,
    SuperModule,
}

impl Emitter<'_> {
    pub(super) fn record_block_item(&mut self, node: Node<'_>, id: SymbolId) {
        let symbol = &self.raw.symbols[id.0 as usize];
        if self.functions.is_empty() || symbol.owner.is_some() {
            return;
        }
        let kind = match symbol.kind {
            SymbolKind::Function | SymbolKind::Constant | SymbolKind::Variable => {
                BlockItemKind::Value(id)
            }
            SymbolKind::Struct if names_a_value(node) => BlockItemKind::Value(id),
            SymbolKind::Macro => BlockItemKind::Macro(id),
            SymbolKind::Namespace => BlockItemKind::Module(node.end_byte()),
            _ => return,
        };
        let name = symbol.name.clone();
        let Some(block) = enclosing_block(node) else {
            return;
        };
        if let BlockItemKind::Module(module) = kind
            && let Some(enclosing) = self.modules.last()
        {
            self.module_parents.insert(module, enclosing.end);
        }
        let start = match kind {
            BlockItemKind::Macro(_) => node.end_byte(),
            _ => block.start_byte(),
        };
        self.push_block_item(name, start..block.end_byte(), kind);
    }

    fn push_block_item(&mut self, name: String, scope: Range<usize>, kind: BlockItemKind) {
        let module = self.modules.last().map(|module| module.end);
        self.block_items.entry(name).or_default().push(BlockItem {
            scope,
            module,
            kind,
        });
    }

    // constraint: the names of a `use` are its directives from `first_directive` on, each in scope in the whole block
    pub(super) fn scope_use_to_block(&mut self, block: Range<usize>, first_directive: usize) {
        for at in first_directive..self.raw.directives.len() {
            let name = self.raw.directives[at].names[0].clone();
            self.push_block_item(name, block.clone(), BlockItemKind::Import(at));
        }
    }

    pub(super) fn in_use_scope(&self, name: &str, at: usize, module: Option<usize>) -> bool {
        block_use(&self.block_items, name, at, module).is_some()
    }

    // constraint: the names a block's `use` can bring only inside the block: a bare call's, the type a call is made
    // through, `Config` in `Config::load()`, and a declared type's, each with the byte it starts at and the inline
    // module around it
    pub(super) fn scoped_names(&self) -> impl Iterator<Item = (&str, usize, Option<usize>)> {
        let typed =
            (self.typed_names.iter()).map(|(name, at, module)| (name.as_str(), *at, *module));
        let called = (self.block_calls.iter()).filter_map(|call| {
            let name = match &call.form {
                CallForm::Plain | CallForm::Macro => &self.raw.calls[call.index].callee,
                CallForm::Path(segments) => match segments.as_slice() {
                    [PathSegment::Name(name)] if names_a_type(name) => name,
                    _ => return None,
                },
            };
            Some((name.as_str(), call.at, call.module))
        });
        called.chain(typed)
    }

    pub(super) fn record_block_call(&mut self, node: Node<'_>, form: CallForm) {
        self.block_calls.push(BlockCall {
            index: self.raw.calls.len() - 1,
            at: node.start_byte(),
            module: self.modules.last().map(|module| module.end),
            form,
        });
    }

    // constraint: a `macro_rules!` is in scope textually, so it is found across an inline module boundary too
    fn innermost_block_item(
        &self,
        name: &str,
        call: &BlockCall,
        wanted: impl Fn(BlockItemKind) -> bool,
    ) -> Option<BlockItemKind> {
        self.block_items
            .get(name)?
            .iter()
            .filter(|item| {
                wanted(item.kind)
                    && (item.module == call.module || matches!(item.kind, BlockItemKind::Macro(_)))
                    && item.scope.contains(&call.at)
            })
            .min_by_key(|item| item.scope.len())
            .map(|item| item.kind)
    }

    fn path_module(&self, segments: &[PathSegment], call: &BlockCall) -> Option<usize> {
        let (first, rest) = segments.split_first()?;
        let mut module = match first {
            PathSegment::Name(name) => match self.innermost_block_item(name, call, |kind| {
                matches!(kind, BlockItemKind::Module(_) | BlockItemKind::Import(_))
            })? {
                BlockItemKind::Module(module) => module,
                _ => return None,
            },
            PathSegment::SelfModule => call.module?,
            PathSegment::SuperModule => *self.module_parents.get(&call.module?)?,
        };
        for segment in rest {
            module = match segment {
                PathSegment::Name(name) => self.inner_module(name, module)?,
                PathSegment::SuperModule => *self.module_parents.get(&module)?,
                PathSegment::SelfModule => return None,
            };
        }
        Some(module)
    }

    fn inner_module(&self, name: &str, module: usize) -> Option<usize> {
        self.block_items
            .get(name)?
            .iter()
            .find_map(|item| match item.kind {
                BlockItemKind::Module(inner) if item.scope.end == module => Some(inner),
                _ => None,
            })
    }

    // constraint: a `use` of the name shadows an item everywhere in its block and leaves the call unbound
    fn block_item_of(&self, call: &BlockCall) -> Option<SymbolId> {
        let site = &self.raw.calls[call.index];
        let found = match &call.form {
            CallForm::Plain => self.innermost_block_item(&site.callee, call, |kind| {
                matches!(kind, BlockItemKind::Value(_) | BlockItemKind::Import(_))
            })?,
            CallForm::Macro => self.innermost_block_item(&site.callee, call, |kind| {
                matches!(kind, BlockItemKind::Macro(_) | BlockItemKind::Import(_))
            })?,
            CallForm::Path(segments) => {
                let module = self.path_module(segments, call)?;
                return self.block_items.get(&site.callee)?.iter().find_map(|item| {
                    match item.kind {
                        BlockItemKind::Value(id) if item.scope.end == module => Some(id),
                        _ => None,
                    }
                });
            }
        };
        match found {
            BlockItemKind::Value(id) | BlockItemKind::Macro(id) => Some(id),
            _ => None,
        }
    }

    // constraint: a call that names an item of a block around it is a local call of that item, which no other file
    // can reach; it leaves the calls in their order, and the block calls are recorded in the order of the calls
    pub(super) fn bind_block_item_calls(&mut self) {
        let bound: Vec<(usize, SymbolId)> = self
            .block_calls
            .iter()
            .filter_map(|call| Some((call.index, self.block_item_of(call)?)))
            .collect();
        if bound.is_empty() {
            return;
        }
        let mut bound = bound.into_iter().peekable();
        let mut index = 0;
        let local_calls = &mut self.raw.local_calls;
        self.raw.calls.retain(|call| {
            let at = index;
            index += 1;
            let Some((_, local)) = bound.next_if(|&(bound_at, _)| bound_at == at) else {
                return true;
            };
            let mut local_call = LocalCall::new(call.site_of, local, call.line);
            local_call.in_closure = call.in_closure;
            local_calls.push(local_call);
            false
        });
    }
}

// constraint: the directive of the innermost `use` of the name in scope at the byte, within the inline module around it
pub(super) fn block_use(
    items: &HashMap<String, Vec<BlockItem>>,
    name: &str,
    at: usize,
    module: Option<usize>,
) -> Option<usize> {
    (items.get(name)?.iter())
        .filter(|item| item.module == module && item.scope.contains(&at))
        .filter_map(|item| match item.kind {
            BlockItemKind::Import(directive) => Some((item.scope.len(), directive)),
            _ => None,
        })
        .min()
        .map(|(_, directive)| directive)
}

// constraint: the block of an item in an `extern` block is the block around the `extern` block
fn enclosing_block(node: Node<'_>) -> Option<Node<'_>> {
    let parent = node.parent();
    match parent.and_then(|list| list.parent()) {
        Some(foreign) if foreign.kind() == "foreign_mod_item" => foreign.parent(),
        _ => parent,
    }
}

// constraint: a unit or tuple struct names a value, its constructor, and a struct with named fields does not
fn names_a_value(node: Node<'_>) -> bool {
    node.kind() == "struct_item"
        && node
            .child_by_field_name("body")
            .is_none_or(|body| body.kind() != "field_declaration_list")
}

pub(super) fn path_segments(path: Node<'_>, source: &[u8]) -> Option<Vec<PathSegment>> {
    let mut path = path;
    let mut segments = Vec::new();
    while path.kind() == "scoped_identifier" {
        let name = path.child_by_field_name("name")?;
        segments.push(match name.kind() {
            "identifier" => PathSegment::Name(text(name, source)),
            "super" => PathSegment::SuperModule,
            _ => return None,
        });
        path = path.child_by_field_name("path")?;
    }
    segments.push(match path.kind() {
        "identifier" => PathSegment::Name(text(path, source)),
        "self" => PathSegment::SelfModule,
        "super" => PathSegment::SuperModule,
        _ => return None,
    });
    segments.reverse();
    Some(segments)
}
