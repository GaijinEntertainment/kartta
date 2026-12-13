use std::collections::HashMap;

use kartta_lang::{Access, LocalCall, RawExtraction, SymbolId};

/// A property of one object literal: the literal's first byte and the property's name.
type Property<'s> = (usize, &'s [u8]);

/// The accessors the object literals of one file declare, the getter first, and the member uses of the values those
/// literals initialize, which may precede the literal in the file.
#[derive(Default)]
pub(super) struct Literals<'s> {
    accessors: HashMap<Property<'s>, [Option<SymbolId>; 2]>,
    uses: Vec<(SymbolId, Property<'s>, Access, u32, bool)>,
}

impl<'s> Literals<'s> {
    /// Records `accessor` as the getter of `property`, or as its setter where `is_setter`.
    pub(super) fn declare(&mut self, property: Property<'s>, is_setter: bool, accessor: SymbolId) {
        self.accessors.entry(property).or_default()[usize::from(is_setter)] = Some(accessor);
    }

    /// Records the use of `property` that `site_of` makes on `line` with `access`, inside a closure of `site_of` where
    /// `in_closure`.
    pub(super) fn use_property(
        &mut self,
        site_of: SymbolId,
        property: Property<'s>,
        (access, line, in_closure): (Access, u32, bool),
    ) {
        self.uses
            .push((site_of, property, access, line, in_closure));
    }

    // constraint: ECMAScript runs a property's getter for a read and its setter for a write, a read then a write for
    // `++` and `op=`, and no function where the accessor is absent (ecma262 spec.html:13342, :13412-13413, :20379,
    // :21193)
    /// Records a local call of each accessor a recorded use runs.
    pub(super) fn settle(self, raw: &mut RawExtraction) {
        for (site_of, property, access, line, in_closure) in self.uses {
            let Some(&[getter, setter]) = self.accessors.get(&property) else {
                continue;
            };
            let runs = [(access.reads(), getter), (access.writes(), setter)];
            raw.local_calls.extend(
                (runs.into_iter())
                    .filter_map(|(runs, accessor)| accessor.filter(|_| runs))
                    .map(|accessor| {
                        let mut call = LocalCall::new(site_of, accessor, line);
                        call.in_closure = in_closure;
                        call
                    }),
            );
        }
    }
}
