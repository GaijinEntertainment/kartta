//! The bytes a graph says it holds, against what a counting allocator saw it keep.
//!
//! One test in a binary of its own: the allocator counts every thread of the process, so no other test may run beside
//! it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use kartta_graph::{Graph, Limits};
use kartta_lang::{
    CallRef, Callable, CallableRole, Conventions, Extraction, ImplementsAssertion, ImportBinding,
    IncludeRef, LocalCall, RawReExport, ReExport, Receiver, Symbol, SymbolId, SymbolKind, UseRef,
};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call forwards to the system allocator with the layout it was given, and only counts beside it.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract for `alloc` is the system allocator's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract for `dealloc` is the system allocator's.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        LIVE.fetch_add(new_size, Ordering::Relaxed);
        // SAFETY: the caller's contract for `realloc` is the system allocator's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn module(path: &str, package: &str, dependencies: &Arc<str>) -> Extraction {
    let mut extraction = Extraction::default();
    path.clone_into(&mut extraction.file);
    let mut server = Symbol::new("Server", SymbolKind::Struct, 1, 30);
    server.parents = vec!["Handler".to_owned()];
    server.signature = Some("type Server struct".to_owned());
    let mut serve = Symbol::new("Serve", SymbolKind::Method, 2, 20);
    serve.owner = Some("Server".to_owned());
    "Server.Serve".clone_into(&mut serve.qualified_name);
    serve.value_types = vec!["error".to_owned()];
    let local = Symbol::new("retry", SymbolKind::Function, 3, 5);
    extraction.symbols = vec![server, serve, local];
    extraction.local_symbols = vec![SymbolId(2)];
    extraction.callables = vec![Callable::new(
        SymbolId(1),
        "Server.Serve".to_owned(),
        CallableRole::Definition,
    )];
    extraction.calls = vec![
        CallRef::new(SymbolId(1), "Listen".to_owned(), Some("net".to_owned()), 6),
        CallRef::new(SymbolId(1), "Close".to_owned(), None, 7),
    ];
    extraction.local_calls = vec![LocalCall::new(SymbolId(1), SymbolId(2), 8)];
    extraction.uses = vec![UseRef::new(
        SymbolId(1),
        "Timeout".to_owned(),
        Receiver::Bare,
        9,
    )];
    extraction.includes = vec![IncludeRef::new("net/conn.go".to_owned())];
    extraction.re_exports = vec![ReExport::from(RawReExport::new(
        "Conn".to_owned(),
        "Conn".to_owned(),
        "./conn".to_owned(),
    ))];
    extraction.bindings = vec![ImportBinding::new(
        None,
        Some("net".to_owned()),
        "net".to_owned(),
    )];
    extraction.package = Some(package.to_owned());
    extraction.dependencies = Some(Arc::clone(dependencies));
    extraction.assertions = vec![ImplementsAssertion::new(
        "Server".to_owned(),
        "Handler".to_owned(),
    )];
    extraction.test_includes = vec!["net/conn.go".to_owned()];
    extraction.build_constraint = Some("linux".to_owned());
    extraction.exports_only = true;
    extraction
}

#[test]
fn a_graph_counts_every_byte_its_files_and_queries_left_allocated() {
    // constraint: a spawned pool thread still allocates and frees after `install` returns, so this thread is the pool
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .use_current_thread()
        .build()
        .expect("one thread");
    let mut warm = Graph::new(Conventions::default());
    warm.insert(&module("warm/w.go", "warm", &Arc::from("warm")));
    pool.install(|| drop(warm.search("server serve", 5)));
    drop(warm);
    let before = LIVE.load(Ordering::Relaxed);
    let mut graph = Graph::new(Conventions::default());
    let shared: Arc<str> = Arc::from("net\nio");
    for at in 0..40 {
        let own = Arc::from(format!("srv/s{at}\nnet"));
        let dependencies = if at < 20 { &shared } else { &own };
        graph.insert(&module(
            &format!("srv/s{at}/server.go"),
            &format!("srv/s{at}"),
            dependencies,
        ));
    }
    graph.insert(&module("net/conn.go", "net", &shared));
    drop(shared);
    assert!(graph.remove("srv/s7/server.go"));
    let found = pool.install(|| graph.search("server serve", 5).total);
    assert!(found > 0, "the search reads the files' words");
    let callers = graph.callers("Close", Limits::new(2));
    drop(callers);

    let held = LIVE.load(Ordering::Relaxed) - before;

    assert_eq!(graph.allocated_bytes(), held);
}
