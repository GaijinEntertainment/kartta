use kartta_lang::Accessor;

// constraint: a C# or a Kotlin property is one symbol whose code holds its accessors' bodies and its initializer, of
// which a read runs the getter alone and a write the setter alone (C# standard `classes.md`:3787, :3872 and :3661,
// Kotlin specification `declarations.md`:1438 and :1341)
/// A set of the parts a walk tells apart in a symbol's code: a property's getter, its setter, and the rest, which is a
/// property's initializer and all the code of a symbol that holds no accessor of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Parts(u8);

impl Parts {
    pub(crate) const NONE: Self = Self(0);
    pub(crate) const REST: Self = Self(1);
    pub(crate) const ALL: Self = Self(0b111);

    /// The part that holds what `accessor` holds, the rest for none.
    pub(crate) const fn of(accessor: Option<Accessor>) -> Self {
        match accessor {
            None => Self::REST,
            Some(Accessor::Getter) => Self(1 << 1),
            Some(Accessor::Setter) => Self(1 << 2),
        }
    }

    pub(crate) const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(crate) const fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }
}
