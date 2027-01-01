//! The index following edits to its tree: the watch that takes each edit in by itself, and the `refresh` tool, over
//! the whole tree and at named paths.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test), so the client's helpers fail the test by a failed expectation"
)]

#[expect(
    dead_code,
    reason = "the helpers serve every test crate, and this one calls some of them"
)]
mod common;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use common::{Answer, COMPACT_UNFOLLOWED, Client, UNFOLLOWED, go_module, rooted, tree};

// constraint: fseventsd hands a change over only after every change the host made before it, minutes late on a
// busy host, so a test waits for what it expects, and this bound ends only a wait for a change that never comes
/// How long a test waits for the watch to take an edit in.
const PATIENCE: Duration = Duration::from_secs(300);

/// Appends a function named `name` to the Go file at `path` under `root`.
fn add_function(root: &Path, path: &str, name: &str) {
    let mut file = OpenOptions::new()
        .append(true)
        .open(root.join(path))
        .expect("the file opens");
    writeln!(file, "\nfunc {name}() {{}}").expect("the file is written");
}

fn defines(client: &mut Client, name: &str) -> bool {
    client
        .answer("find_symbols", &json!({"query": name}))
        .contains(&format!("<hit name=\"{name}\""))
}

#[test]
fn a_watched_index_takes_in_an_edit_by_itself() {
    let tree = go_module();
    let mut client = Client::start(&[]);
    let indexed = client.index(tree.path());

    for name in ["Added", "AddedOnceTheWatchRuns"] {
        add_function(tree.path(), "pkg/service.go", name);
        let deadline = Instant::now() + PATIENCE;
        while !defines(&mut client, name) {
            assert!(
                Instant::now() < deadline,
                "the watch did not take {name} in"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    assert!(indexed.contains(" watch=\"following\" "), "{indexed}");
}

#[test]
fn an_unwatched_index_takes_in_an_edit_only_through_a_refresh_of_the_tree() {
    let tree = go_module();
    let mut client = Client::unwatched(&[]);
    let indexed = client.index(tree.path());
    add_function(tree.path(), "pkg/service.go", "Added");

    assert!(
        indexed.contains(" watch=\"off: turned off in the server configuration\" "),
        "{indexed}"
    );
    assert!(
        !defines(&mut client, "Added"),
        "an edit is not seen before a refresh"
    );
    let answer = client.answer("refresh", &json!({}));

    assert!(answer.starts_with("<refresh walked=\"tree\""), "{answer}");
    assert!(answer.contains(" extracted=\""), "{answer}");
    assert!(defines(&mut client, "Added"));
}

/// What a call answers, its text whole, which [`Client::call`] cuts at [`UNFOLLOWED`] and [`COMPACT_UNFOLLOWED`].
fn whole_answer(client: &mut Client, tool: &str, mut arguments: Value, root: &Path) -> Answer {
    arguments["root"] = json!(root);
    let result = client.request("tools/call", &json!({"name": tool, "arguments": arguments}));
    Answer {
        text: result["content"][0]["text"]
            .as_str()
            .expect("the answer is text")
            .to_owned(),
        is_error: result["isError"].as_bool().unwrap_or(false),
    }
}

#[test]
fn only_an_answer_that_can_lack_a_change_says_that_the_index_does_not_follow_the_tree() {
    let tree = go_module();
    let root = tree.path();
    let mut watched = Client::start(&[root]);
    let mut unwatched = Client::unwatched(&[root]);
    watched.wait_for_index();
    unwatched.wait_for_index();

    let name = json!({"name": "New"});
    for (tool, arguments) in [
        ("find_files", json!({"pattern": "service"})),
        ("glob_files", json!({"globs": ["gone.go"]})),
        ("grep", json!({"patterns": ["gone"]})),
        ("list_dir", json!({})),
        ("find_symbols", json!({"query": "gone"})),
        ("task_files", json!({"task": "greet by name"})),
        ("read_definitions", json!({"names": ["New"]})),
        ("find_implementations", json!({"name": "Service"})),
        ("find_importers", json!({"file": "pkg/service.go"})),
        ("file_outline", json!({"file": "gone.go"})),
        ("find_call_path", json!({"from": "main", "to": "Greet"})),
        ("find_references", name.clone()),
        ("find_unused", json!({})),
        ("find_callers", name.clone()),
        ("find_callees", name),
    ] {
        let followed = whole_answer(&mut watched, tool, arguments.clone(), root);
        let unfollowed = whole_answer(&mut unwatched, tool, arguments, root);

        assert!(!followed.text.contains(UNFOLLOWED), "{tool}: {followed:?}");
        assert_eq!(
            unfollowed.text,
            format!("{}{UNFOLLOWED}", followed.text),
            "{tool}"
        );
        assert_eq!(unfollowed.is_error, followed.is_error, "{tool}");
    }
    for tool in ["index_root", "index_stats", "refresh"] {
        let answer = whole_answer(&mut unwatched, tool, json!({}), root).text;

        assert!(!answer.contains(UNFOLLOWED), "{tool}: {answer}");
    }
}

#[test]
fn a_compact_answer_says_that_the_index_does_not_follow_the_tree_and_names_the_call_that_reads_it()
{
    let tree = go_module();
    let root = tree.path();
    let mut watched = Client::serving(None, &[root]);
    let mut command = Client::command(&[root], "off");
    command.env_remove("KARTTA_TOOLS");
    let mut unwatched = Client::launch(command);

    for (tool, arguments) in [
        ("glob", json!({"pattern": "added.go"})),
        ("grep", json!({"pattern": "Added"})),
        ("find_usages", json!({"name": "Added"})),
        ("find_call_path", json!({"from": "main", "to": "Added"})),
        ("read_definitions", json!({"name": "Added"})),
    ] {
        let followed = whole_answer(&mut watched, tool, arguments.clone(), root).text;
        let answer = whole_answer(&mut unwatched, tool, arguments, root).text;

        assert!(!followed.contains(COMPACT_UNFOLLOWED), "{tool}: {followed}");
        assert_eq!(answer, format!("{followed}{COMPACT_UNFOLLOWED}"), "{tool}");
    }
    add_function(root, "pkg/service.go", "Added");
    let refreshed = whole_answer(
        &mut unwatched,
        "index_stats",
        json!({"refresh": true}),
        root,
    )
    .text;
    let found = whole_answer(
        &mut unwatched,
        "read_definitions",
        json!({"name": "Added"}),
        root,
    )
    .text;

    assert!(!refreshed.contains(COMPACT_UNFOLLOWED), "{refreshed}");
    assert!(found.contains("func Added() {}"), "{found}");
}

#[test]
fn a_refresh_of_named_paths_walks_those_alone() {
    let tree = go_module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    add_function(tree.path(), "pkg/service.go", "Added");

    let answer = client.answer(
        "refresh",
        &json!({"paths": ["pkg/service.go", "README.md"]}),
    );

    assert!(
        answer.starts_with("<refresh walked=\"2\" extracted=\"1\" elapsed_ms=\""),
        "{answer}"
    );
    assert!(defines(&mut client, "Added"));
}

#[test]
fn named_paths_past_the_limit_walk_the_tree_and_say_how_many_parts_they_came_to() {
    let tree = go_module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    let mut paths: Vec<String> = (0..51).map(|at| format!("pkg/gone{at}.go")).collect();
    paths.extend(["build/out/a.o".to_owned(), "build/b.o".to_owned()]);

    let answer = client.answer("refresh", &json!({ "paths": paths }));

    assert!(answer.starts_with("<refresh walked=\"tree\""), "{answer}");
    assert!(
        answer.contains(" widened=\"53\" parts=\"52\" limit=\"50\" "),
        "the two paths inside build/, which the index lacks, come to one part: {answer}"
    );
}

#[test]
fn a_cache_failure_leaves_the_stats_once_a_refresh_writes_to_the_cache() {
    let tree = tree(&[("a.py", "def a(): return 1\n"), ("b.txt", "")]);
    let scratch = tempfile::tempdir().expect("a temporary directory");
    let cache = scratch.path().join("cache");
    std::fs::write(&cache, "").expect("a file stands at the cache directory");
    let mut command = Client::command(&[], "off");
    command.env("KARTTA_CACHE_DIR", &cache);
    let mut client = Client::launch(command);
    let built = client.index(tree.path());
    let mut edit_and_refresh = |text: &str, path: &str| {
        std::fs::write(tree.path().join("a.py"), text).expect("the file is written");
        client.answer("refresh", &json!({"paths": [path]}));
        let stats = client.answer("index_stats", &json!({}));
        stats.matches("cannot share per-file data through").count()
    };

    let failing = edit_and_refresh("def a(): return 2\n", "a.py");
    std::fs::remove_file(&cache).expect("the cache directory is free");
    let unread = edit_and_refresh("def a(): return 3\n", "b.txt");
    let written = edit_and_refresh("def a(): return 4\n", "a.py");

    assert!(
        built.contains("cannot share per-file data through"),
        "{built}"
    );
    assert_eq!((failing, unread, written), (1, 1, 0));
}

#[test]
fn a_refresh_that_finds_no_change_says_so() {
    let tree = go_module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());

    let answer = client.answer("refresh", &json!({"paths": ["README.md"]}));

    assert!(
        answer.ends_with(">nothing changed - the index already matched the tree</refresh>"),
        "{answer}"
    );
}

#[test]
fn a_refresh_names_the_fix_for_an_absolute_path_and_a_missing_index() {
    let tree = go_module();
    let mut client = Client::unwatched(&[]);

    let unindexed = client.call("refresh", &json!({"root": tree.path()}));
    client.index(tree.path());
    let absolute = client.call("refresh", &json!({"paths": ["/etc/hosts"]}));

    assert!(
        unindexed.is_error && unindexed.text.contains("call index_root with root"),
        "{unindexed:?}"
    );
    assert!(
        absolute.is_error && absolute.text.contains("relative to the repository root"),
        "{absolute:?}"
    );
}

#[test]
fn a_refresh_refuses_a_path_spelled_the_windows_way_and_names_what_is_wrong() {
    let tree = go_module();
    let mut client = Client::unwatched(&[]);
    client.index(tree.path());
    add_function(tree.path(), "pkg/service.go", "Added");

    let drive = client.call("refresh", &json!({"paths": ["C:\\repo\\pkg\\service.go"]}));
    let rooted = client.call("refresh", &json!({"paths": ["\\repo\\pkg\\service.go"]}));
    let backslash = client.call("refresh", &json!({"paths": ["pkg\\service.go"]}));
    let climbing = client.call("refresh", &json!({"paths": ["../app/pkg/service.go"]}));
    let refused = defines(&mut client, "Added");
    let slash = client.answer("refresh", &json!({"paths": ["pkg/service.go"]}));

    let fix = "pass paths relative to the repository root, with / between names, as find_files prints them";
    for (refusal, fault) in [
        (
            &drive,
            r#""C:\\repo\\pkg\\service.go" starts with the drive C:"#,
        ),
        (&rooted, r#""\\repo\\pkg\\service.go" is absolute"#),
        (
            &backslash,
            r#""pkg\\service.go" separates its names with \"#,
        ),
        (
            &climbing,
            r#""../app/pkg/service.go" holds a .. name, which may leave the root"#,
        ),
    ] {
        assert!(refusal.is_error, "{refusal:?}");
        assert_eq!(refusal.text, format!("{fault} - {fix}"));
    }
    assert!(!refused, "a refused path refreshes nothing");
    assert!(
        slash.starts_with("<refresh walked=\"1\" extracted=\"1\" "),
        "{slash}"
    );
    assert!(defines(&mut client, "Added"));
}

#[test]
fn indexing_another_root_while_the_first_is_watched_answers_for_the_second() {
    let first = go_module();
    let second = tree(&[("lib/only.go", "package lib\n\nfunc Only() {}\n")]);
    let mut client = Client::start(&[]);
    client.index(first.path());
    for at in 0..20 {
        add_function(first.path(), "pkg/service.go", &format!("Edit{at}"));
    }

    let (answered, answer) = mpsc::channel();
    let root = second.path().to_owned();
    std::thread::spawn(move || {
        let indexed = client.index(&root);
        let found = client.answer("find_files", &json!({"pattern": "go"}));
        let _ = answered.send((indexed, found));
    });
    let (indexed, found) = answer
        .recv_timeout(Duration::from_secs(20))
        .expect("the rebuild answers while the first index is watched");

    assert!(
        rooted(&indexed, second.path()).starts_with("<index root=\"<root>\" files=\"1\""),
        "{indexed}"
    );
    assert_eq!(found, "lib/only.go");
}
