//! What a PHP call on a value of a type the graph does not hold, as a library's interface, reaches: the method in each
//! class of the tree below that type, and no method of another class.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Walk};

/// Each symbol `walk` reached, with what the call goes through, a type outside the graph in brackets.
fn reached(walk: &Walk<'_>) -> Vec<String> {
    let mut reached: Vec<String> = (walk.reached.iter())
        .map(|reached| {
            let through = (reached.through)
                .map(|member| format!(" through {}", member.qualified_name))
                .or_else(|| {
                    (reached.through_outside).map(|outside| format!(" through [{outside}]"))
                });
            format!(
                "{}{}",
                reached.symbol.qualified_name,
                through.unwrap_or_default()
            )
        })
        .collect();
    reached.sort();
    reached
}

/// What `callers` of each of `targets` reaches one call away and then what `callees` of each of `bodies` does, the
/// calls it leaves unbound counted at the end, over one PHP file.
fn walks(source: &str, targets: &[&str], bodies: &[&str]) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    fs::write(tree.path().join("app.php"), source).expect("the file is written");
    let languages = kartta_languages::select(["php"]).expect("the language is known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    let (_, graph) = outcome
        .engine
        .graph_of("app.php")
        .expect("PHP claims the file");
    let called = (targets.iter())
        .map(|name| {
            reached(
                &graph
                    .callers(*name, Limits::new(1))
                    .expect("the name is defined"),
            )
        })
        .collect();
    let calls = (bodies.iter())
        .map(|name| {
            let walk = graph
                .callees(*name, Limits::new(1))
                .expect("the name is defined");
            let mut lines = reached(&walk);
            if walk.unresolved > 0 {
                lines.push(format!("{} unresolved", walk.unresolved));
            }
            lines
        })
        .collect();
    (called, calls)
}

#[test]
fn a_call_on_a_library_s_interface_reaches_the_method_of_a_class_that_implements_it() {
    let (callers, calls) = walks(
        r"<?php
namespace App;

use Psr\Log\LoggerInterface;

interface Inside { function warn(string $text); }

class FileLogger implements LoggerInterface, Inside {
    function error(string $text) {}
    function warn(string $text) {}
}
class Unrelated {
    function error(string $text) {}
    function info(string $text) {}
}
class Job {
    function __construct(private LoggerInterface $log, private Inside $inside) {}
    function run() { $this->log->error('run'); }
    function given(LoggerInterface $log) { $log->error('given'); }
    function logger(): LoggerInterface { return $this->log; }
    function returned() { $this->logger()->error('returned'); }
    function control() { $this->inside->warn('control'); }
    function info() { $this->log->info('info'); }
}
",
        &["FileLogger::error", "FileLogger::warn", "Unrelated::error"],
        &["Job::run", "Job::control", "Job::info"],
    );

    assert_eq!(
        callers,
        [
            vec![
                r"App\Job::given through [Psr\Log\LoggerInterface]",
                r"App\Job::returned through [Psr\Log\LoggerInterface]",
                r"App\Job::run through [Psr\Log\LoggerInterface]"
            ],
            vec![r"App\Job::control through App\Inside::warn"],
            vec![]
        ]
    );
    assert_eq!(
        calls,
        [
            vec![r"App\FileLogger::error through [Psr\Log\LoggerInterface]"],
            vec![
                r"App\FileLogger::warn through App\Inside::warn",
                r"App\Inside::warn"
            ],
            vec!["1 unresolved"]
        ]
    );
}

#[test]
fn a_class_is_below_the_full_name_of_an_outside_type_by_any_spelling_and_any_depth() {
    let (callers, _) = walks(
        r"<?php
namespace App;

use Other\Logger as OtherLogger;
use Psr\Logger as PsrLogger;
use Psr\Logger;

abstract class Base implements PsrLogger {}
class Below extends Base { function log() {} }
interface Wider extends \Psr\Logger {}
class Widest implements Wider { function log() {} }
class Other implements OtherLogger { function log() {} }

function psr(Logger $log) { $log->log(); }
function other(OtherLogger $log) { $log->log(); }
function made() { return new class implements Logger { function log() {} }; }
",
        &["Below::log", "Widest::log", "Other::log", "{made}::log"],
        &[],
    );

    assert_eq!(
        callers,
        [
            [r"App\psr through [Psr\Logger]"],
            [r"App\psr through [Psr\Logger]"],
            [r"App\other through [Other\Logger]"],
            [r"App\psr through [Psr\Logger]"],
        ]
    );
}

#[test]
fn a_private_method_below_an_outside_type_is_reached_from_its_own_class_alone() {
    let (callers, calls) = walks(
        r"<?php
namespace App;

use Vendor\Ancestor;

class Holder extends Ancestor {
    private function hidden() {}
    function shown() {}
    function same(Ancestor $other) { $other->hidden(); }
}
class Beside extends Ancestor {
    function sibling(Ancestor $other) { $other->hidden(); }
}

function outside(Ancestor $value) { $value->hidden(); }
function control(Ancestor $value) { $value->shown(); }
",
        &["Holder::hidden", "Holder::shown"],
        &["Holder::same", "Beside::sibling", "outside"],
    );

    assert_eq!(
        callers,
        [
            [r"App\Holder::same through [Vendor\Ancestor]"],
            [r"App\control through [Vendor\Ancestor]"],
        ]
    );
    assert_eq!(
        calls,
        [
            [r"App\Holder::hidden through [Vendor\Ancestor]"],
            ["1 unresolved"],
            ["1 unresolved"],
        ]
    );
}

#[test]
fn a_call_that_runs_no_class_below_an_outside_type_reaches_none() {
    let (callers, calls) = walks(
        r"<?php
namespace App;

use Vendor\Client;

class Traced extends Client {
    function __construct() {}
    function send() {}
    function wrap(Client $inner) { $inner->send(); return new Decorated($inner); }
}
class Cached extends Client { function send() {} function ping(Client $next) { $next->ping(); } }
class Decorated extends Client {
    function __construct(private Client $inner) {}
    function send() { $this->inner->send(); }
}

function made() { $client = new Client; $client->send(); }
function named() { \Vendor\Client::send(); }
function built(Client $client) { new Traced; $client->send(); }
function either(Client|Traced $client) { $client->send(); }
",
        &["Traced::send", "Cached::send", "Decorated::send"],
        &["made", "named", "built", "Decorated::send", "Cached::ping"],
    );

    let outside = |name: &str| format!(r"App\{name} through [Vendor\Client]");
    assert_eq!(
        callers,
        [
            vec![
                outside("Decorated::send"),
                outside("Traced::wrap"),
                outside("built")
            ],
            vec![outside("Decorated::send"), outside("Traced::wrap")],
            vec![outside("Traced::wrap")],
        ]
    );
    assert_eq!(
        calls,
        [
            vec!["2 unresolved".to_owned()],
            vec!["1 unresolved".to_owned()],
            vec![
                r"App\Traced".to_owned(),
                r"App\Traced::__construct".to_owned(),
                outside("Traced::send"),
            ],
            vec![outside("Cached::send"), outside("Traced::send")],
            vec!["1 unresolved".to_owned()],
        ]
    );
}
