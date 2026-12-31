//! The accessors of a property, each a method whose decorator makes it the property's getter, setter or deleter.

// constraint: each makes a descriptor whose `__get__` runs the function it decorates where an instance is read:
// `property` (`property_descr_get`, Objects/descrobject.c:1685 of cpython), its subclass `abstractproperty`
// (Lib/abc.py:68), `functools.cached_property` (Lib/functools.py:1153), and `x.getter`, which copies the property `x`
// with another getter (`property_copy`, Objects/descrobject.c:1786)
/// The last names of the decorators that make a method a property's getter.
pub(crate) const GETTERS: &[&str] = &["property", "cached_property", "abstractproperty", "getter"];

/// The last name of the decorator that makes a method a property's setter, `x.setter`.
pub(crate) const SETTER: &str = "setter";

const DELETER: &str = "deleter";

/// Whether `decorator`, as written after its `@`, makes a method of `name` an accessor of the property of that name:
/// one that makes a property, or one of the property `name`, which a subclass takes from the class that holds it,
/// `Box.size.setter`.
pub(crate) fn makes_an_accessor(decorator: &str, name: &str) -> bool {
    let (object, last) = decorator.rsplit_once('.').unwrap_or(("", decorator));
    match last {
        "getter" | SETTER | DELETER => object.rsplit('.').next() == Some(name),
        _ => GETTERS.contains(&last),
    }
}

/// The last name of the decorator a method's signature opens with, which only an accessor's does.
fn accessor(signature: &str) -> Option<&str> {
    let decorator = signature.strip_prefix('@')?.split_whitespace().next()?;
    decorator.rsplit('.').next()
}

/// The last name of the decorator that makes the method `signature` heads a property's setter or deleter.
pub(crate) fn writer(signature: &str) -> Option<&str> {
    accessor(signature).filter(|last| !GETTERS.contains(last))
}

/// Whether the method `own` heads may run where a call binds the one `parent` heads, a method of its name in a class
/// above: a setter stands for a setter alone and a deleter for a deleter, while a getter and a method that is no
/// accessor stand for each other, since a call of the name, `self.size()`, reads it first.
pub(crate) fn overrides(own: &str, parent: &str) -> bool {
    writer(own) == writer(parent)
}
