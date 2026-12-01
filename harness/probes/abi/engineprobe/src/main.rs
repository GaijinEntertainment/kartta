//! usage: engineprobe <empty-dir>. What the public layer does with what the wire refuses.
use std::fs;
use kartta::{BuildOptions, Engine};

/// `EngineRefresh::dropped` as one text on either side of kartta 0e771c43, which turned it from `Option<usize>` into
/// `usize`: `3` for `Some(3)` and for `3`, `None` for `None`, so a base log and a tip log print alike.
trait Dropped {
    fn shown(&self) -> String;
}

impl Dropped for usize {
    fn shown(&self) -> String {
        self.to_string()
    }
}

impl Dropped for Option<usize> {
    fn shown(&self) -> String {
        self.map_or_else(|| "None".to_owned(), |count| count.to_string())
    }
}

fn main() {
    let tree = std::env::args().nth(1).expect("a directory");
    fs::create_dir_all(&tree).expect("the tree");
    let file = format!("{tree}/a.go");
    fs::write(&file, "package a\n\nfunc One() {}\n").expect("a.go");

    let mut stamped = BuildOptions::default();
    stamped.stamps = true;
    let mut engine = Engine::build(&tree, &stamped, kartta_languages::all(), None).expect("build").engine;
    fs::write(&file, "package a\n\nfunc One() {}\nfunc Two() {}\n").expect("a.go");
    // An engine that refuses an absolute path answers an error: the probe prints it, as it prints what one that takes
    // the path does with it.
    match engine.refresh_paths(["/a.go"], None) {
        Ok(absolute) => println!(
            "stamps, refresh_paths([\"/a.go\"]): walked {:?} extracted {} definitions of Two {}",
            absolute.index.walked,
            absolute.extracted,
            engine.graphs().map(|(_, graph)| graph.definitions("Two", None, 10).total).sum::<usize>(),
        ),
        Err(error) => println!("stamps, refresh_paths([\"/a.go\"]): refused {error:?}"),
    }

    let bare = BuildOptions::default();
    let mut engine = Engine::build(&tree, &bare, kartta_languages::all(), None).expect("build").engine;
    // kartta 0e771c43 removed `rebuilt`, and `dropped` became a count: the probe prints what both sides hold.
    match engine.refresh(None) {
        Ok(refresh) => println!("no stamps, refresh: dropped {}", refresh.dropped.shown()),
        Err(error) => println!("no stamps, refresh: refused {error:?}"),
    }

    match Engine::build_watched(&tree, &bare, kartta_languages::all(), None) {
        Ok((outcome, watcher)) => {
            println!("no stamps, build_watched: engine built, watcher started {}", watcher.is_ok());
            drop(outcome);
        }
        Err(error) => println!("no stamps, build_watched: refused {error:?}"),
    }
}
