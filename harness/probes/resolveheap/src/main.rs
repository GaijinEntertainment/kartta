//! The Rust heap one whole resolve of one language spends: the bytes it allocates, and how far it lifts the live heap
//! past where the build left it.
//!
//! usage: resolveheap <root> <language> <runs>

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use kartta::{BuildOptions, Engine, IgnoreSources};

struct Counting;

static LIVE: AtomicU64 = AtomicU64::new(0);
static PEAK: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static BLOCKS: AtomicU64 = AtomicU64::new(0);

fn grown(bytes: u64) {
    TOTAL.fetch_add(bytes, Relaxed);
    BLOCKS.fetch_add(1, Relaxed);
    let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(live, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grown(layout.size() as u64);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as u64, Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

const MB: f64 = 1024.0 * 1024.0;

fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("usage: resolveheap <root> <language> <runs>");
    let language = args.next().expect("usage: resolveheap <root> <language> <runs>");
    let runs: usize = args.next().map_or(3, |runs| runs.parse().expect("a count"));

    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::InTree;
    let languages = kartta_languages::select([language.as_str()]).expect("a known language");
    let engine = Engine::build(std::path::Path::new(&root), &options, languages, None)
        .expect("build")
        .engine;
    // one language selected builds one family's graph, named for the family (`jsts` for typescript)
    let (_, graph) = engine.graphs().next().expect("the language's graph");

    for _ in 0..runs {
        let live = LIVE.load(Relaxed);
        PEAK.store(live, Relaxed);
        let total = TOTAL.load(Relaxed);
        let blocks = BLOCKS.load(Relaxed);
        let resolution = graph.resolution(0);
        let edges = resolution.edges;
        let lifted = PEAK.load(Relaxed) - live;
        std::hint::black_box(edges);
        drop(resolution);
        println!(
            "live before {:.1} MB, peak lift {:.1} MB, allocated {:.1} MB in {} blocks",
            live as f64 / MB,
            lifted as f64 / MB,
            (TOTAL.load(Relaxed) - total) as f64 / MB,
            BLOCKS.load(Relaxed) - blocks,
        );
    }
}
