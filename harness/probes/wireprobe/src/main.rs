//! Usage: `rg --files <root> | wireprobe <root> <lang,lang> <threads> <cap per graph and kind>`, paths on stdin
//! relative to the root or absolute. Builds the tree through the wire, outlines every file, asks `references` of up to
//! `cap` definitions of each data kind per graph, and prints one row per answer, `<graph> <kind> <file> <line> <name>
//! <total> <data_uses_unrecorded> <type_uses_unrecorded>`, then a tally per graph and kind on rows that start with `#`,
//! and on stderr the count of outlines the wire refused.
//!
//! A `build` or `references` the wire refuses ends the probe with exit 1 and the wire's `err`, so a call the wire's
//! params no longer take reads as a failure, never as `asked=0`.

use std::collections::{BTreeMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead};

use kartta_ffi::Kartta;
use serde_json::{Value, json};

const KINDS: [&str; 3] = ["field", "var", "const"];

/// The `limit` of each `references`: the bound the wire filled in before kartta #1141 made it required, so a probe
/// built against either side of that change asks the same call.
const REFERENCES_LIMIT: usize = 500;

/// The `ok` of one wire answer, or its `err` as the failure.
fn call(kartta: &Kartta, method: &str, params: &Value) -> Result<Value, String> {
    let mut answer: Value =
        serde_json::from_slice(&kartta.call(method, params.to_string().as_bytes()))
            .map_err(|error| format!("{method}: the wire answered no JSON: {error}"))?;
    match answer.get_mut("ok") {
        Some(ok) => Ok(ok.take()),
        None => Err(format!("{method} {params} refused: {}", answer["err"])),
    }
}

type Row = (u64, String, u64, String);

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, languages, threads, cap] = &args[..] else {
        panic!("wireprobe <root> <lang,lang> <threads> <cap>");
    };
    let cap: usize = cap.parse().expect("a cap");
    let threads: usize = threads.parse().expect("threads");
    let kartta = Kartta::open(json!({ "root": root }).to_string().as_bytes()).expect("a root");
    let languages: Vec<&str> = languages.split(',').collect();
    let built = call(
        &kartta,
        "build",
        &json!({ "languages": languages, "threads": threads }),
    )?;
    eprintln!("graphs: {}", built["graphs"]);

    let mut symbols: BTreeMap<(String, String), Vec<Row>> = BTreeMap::new();
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let mut refused = 0_usize;
    for path in io::stdin().lock().lines() {
        let path = path.map_err(|error| format!("stdin: {error}"))?;
        let file = path.strip_prefix(&prefix).unwrap_or(&path);
        // A path no graph holds is refused; it holds no data symbol to ask about, so it only counts.
        let Ok(outline) = call(&kartta, "outline", &json!({ "file": file })) else {
            refused += 1;
            continue;
        };
        let Some(found) = outline["symbols"].as_array() else {
            continue;
        };
        let graph = outline["graph"].as_str().unwrap_or("").to_owned();
        for symbol in found {
            let kind = symbol["kind"].as_str().unwrap_or("");
            if !KINDS.contains(&kind) {
                continue;
            }
            let name = symbol["name"].as_str().unwrap_or("").to_owned();
            let line = symbol["line"].as_u64().unwrap_or(0);
            let mut hasher = DefaultHasher::new();
            (file, line, &name).hash(&mut hasher);
            symbols
                .entry((graph.clone(), kind.to_owned()))
                .or_default()
                .push((hasher.finish(), file.to_owned(), line, name));
        }
    }

    for ((graph, kind), rows) in &mut symbols {
        let defined = rows.len();
        rows.sort();
        rows.truncate(cap);
        let (mut flagged, mut with_sites, mut asked) = (0, 0, 0);
        for (_, file, line, name) in rows.iter() {
            let params = json!({
                "name": name, "lang": graph, "path_prefix": file, "line": line, "limit": REFERENCES_LIMIT,
            });
            let answer = call(&kartta, "references", &params)?;
            let matches = answer["matches"]
                .as_array()
                .ok_or_else(|| format!("references {params} answered no matches list: {answer}"))?;
            let Some(part) = matches.first() else {
                continue;
            };
            asked += 1;
            let total = part["total"].as_u64().unwrap_or(0);
            let data = part["data_uses_unrecorded"] == true;
            let types = part["type_uses_unrecorded"] == true;
            flagged += usize::from(data);
            with_sites += usize::from(total > 0);
            println!("{graph}\t{kind}\t{file}\t{line}\t{name}\t{total}\t{data}\t{types}");
        }
        println!(
            "# {graph} {kind}: defined={defined} asked={asked} flagged={flagged} with_sites={with_sites}"
        );
    }
    eprintln!("outlines refused: {refused}");
    Ok(())
}
