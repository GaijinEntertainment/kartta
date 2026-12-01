//! A service.

/// The store the service writes to.
pub trait Store {
    fn put(&self, key: &str);
}

pub struct Memory;

impl Store for Memory {
    fn put(&self, _key: &str) {}
}

impl std::fmt::Display for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "memory")
    }
}

pub fn run(store: &Memory) {
    helper(store);
    helper(store);
}

fn helper(store: &Memory) {
    store.put("a");
}

pub fn new() -> Memory {
    Memory
}
