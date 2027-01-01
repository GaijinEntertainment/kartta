# Dump comparisons

`harness edges`, `harness symbols` and `harness unused`: what moved between two dumps, and the samples a precision
figure is judged on.

## Edges, sites and implementors

- `edges delta <base.tsv> <head.tsv> [--sample N --show POOL[,POOL...]|all --tier T --root TREE --brief --by-target N
  --by-caller N --unbound --caller-path RE --caller-skip RE --callee-path RE --target RE --seed S --context BIN]` keys a
  pair by its caller's and its callee's file, name and definition line (a `sites` row adds its line and access), and
  counts the pairs added, removed and moved (a pair whose confidence changed), and beside them the rows added and
  removed, each a pair at one line of its dump, the call line of an `edges` pair. `renamed` pairs an added pair with the
  removed one it replaces at one call line, under a caller and a target that kept their files and definition lines and
  changed a name. With `--root` each sampled pair prints its source line, and without `--brief` what the line binds on
  the other side. With no `--sample` it prints the counts and any `--by-target` or `--by-caller` tally, and no sample
  rows; the sample draws from each `--show` pool (`added`, `removed`, `moved` or `renamed`, a comma-separated list of
  them, or `all`), `added` by default, under a line naming the pool, its size and how many it drew. `--unbound`, with
  `removed` among the `--show` pools, keeps the removed pairs whose line binds nothing now, `--caller-skip
  '(\.min\.|/lib/|\.bundle|vendor|node_modules|dist/)'` drops bundled callers. `--context BIN` with `--root` runs BIN,
  the `extract` bin (`dump one <rev> --bin extract --print-bin`), over each sampled pair's caller and target files and
  prints under the pair the call at its line with the receiver's type as extracted, type arguments included, the
  target's signature and parents, an extension's first parent naming the type its `this` extends, and a member's owner's
  signature and parents: how the receiver's declared type, a type argument or an extension bound the pair.
  `--defs <base-defs> <head-defs>` takes each side's `defs` dump: it splits the removed pairs whose line binds the same
  target under another caller by the new caller's span against the old one's (same, enclosing, elsewhere, unknown), and
  counts the added and removed pairs whose selected definition, a `sites` target or an `edges` caller, shares its file,
  name and start line with another, marking each sampled one `[shares its line]`.
- `edges calls <base.tsv> <tip.tsv> [--sample N --seed S --root TREE]` compares two `calls` dumps call by call, where
  `delta` reads a call that a change binds to another definition as one pair removed and one added. A call is the same
  in both by its file, line, caller, receiver and name, and by its place among those equal in all of these; a call left
  over pairs without its receiver, which a change to the extraction respells, and counts as `respelled`. It counts
  the calls that gained a binding, lost one and moved to another definition, each by the confidence or the reason on
  both sides, and the calls that only one side holds, which it compares no further. `--sample N` draws N of each of the
  three.
- `edges pooled <base>=<head>[@<root>]... [--from FILE|- --show added|removed|moved --sample N --seed S --tier T
  --from-tier T --target RE --source RE --target-decl RE --owners N --exclude-path RE --verdicts FILE]` draws one random
  sample over the pairs several trees move, tagged by tree (the tree directory's name), after printing each tree's pool
  and the union's. `--tier` and `--from-tier` take a set of confidences, `95,90`, or a floor, `85+`, so one draw weighs
  several tiers. `--source` and `--target-decl` read each tree's root, so every pair needs its `@<root>` with them, and
  a pair whose line they cannot read is dropped and counted as `unread=N` on its tree's line.
  `--target-decl` keeps the pairs whose target's declaration line matches, read in the root as it stands, so with
  `--sample 0` it counts the pairs bound to an enum, an alias or an extension method; it drops an `includes` pair,
  which records no declaration line, without counting it. Draw each side's
  sample this way, not per tree: it weighs each tree by what it moves. `--from -` reads `dump many`'s lines on stdin.
  Each tree's line and the `all` line count the added, removed and moved pairs that pass the filters, and the sample
  draws from the `--show` pool. `--verdicts` reads lines of an earlier `pooled` or `delta` sample, each classified
  with `=> <verdict>` at its end, and ends each sampled pair of the same tree (a `delta` line matches any), kind (an
  added, removed or renamed line of `delta --brief` names none and carries nothing), caller, site, target and target
  file with that verdict, so a classified sample carries to the next delta.
  `--sample 0` prints counts alone, and ends in a blank line, so select `^all` rather than `tail -1`.
  `--context BIN` prints what `delta --context` prints under each sampled pair, running BIN per tree on 200 of its
  sampled files at a time, and needs every `@<root>`.
- `edges judge <language> <tree> <base.tsv> <head.tsv> [--sample N --seed S]` asks the language itself about each row
  that two dumps of `calls` or `sites`, and for Python `includes`, hold apart. It prints per side the rows, how many are
  `right`, `wrong` and `unsettled`, and the share of the right rows among the settled ones, then each reason of the
  unsettled rows with its count, then N wrong rows of each side with what the language names and their source line. Its
  `--help` gives the rules; `/dev/null` as the base judges a whole dump. Each probe reads the sources of the tree alone,
  so a name that comes from a package the tree does not hold is unsettled in TypeScript and C#. `edges judge-selftest`
  checks it, and skips a language whose compiler `setup compilers` has not fetched.
  - TypeScript and JavaScript: the checker of the pinned TypeScript, one program per nearest `tsconfig.json` or
    `jsconfig.json`. A narrowed value of a union names the members of the arms that are left.
  - C#: the pinned Roslyn, with every C# file of the tree in one compilation on the reference assemblies of its SDK. It
    reads no project file, so it parses under the symbols of a current .NET, and a line that `#if` leaves out under them
    is unsettled. A row bound to a definition that `#if` leaves out is judged by the one that the build holds.
  - Python: the syntax alone, by the interpreter that runs the harness. It settles a name of a scope, of an import or of
    a class on the method resolution order; a member of any other value is unsettled.
  - The cost of a probe, as the lowest and the median seconds of 4 runs in turn and the median peak of the private
    bytes, on Windows: TypeScript on vscode (11,784 entries, 37,435 rows) 19.8 s, 20.4 s and 3,017 MB; C# on masstransit
    (6,175 entries, 1,343 rows) 2.4 s, 2.6 s and 407 MB; Python on django (10,135 entries, 7,470 rows) 7.1 s, 7.2 s and
    473 MB, and on sympy (2,303 entries, 17,764 rows) 17.0 s, 17.1 s and 1,209 MB.
- `edges between <edges.tsv> [--caller-path RE --callee-path RE --tier T[,T...]|T+ --source RE --root TREE]`: the
  pairs one dump holds between two parts of a tree, with the caller files, a count per confidence and the most-bound
  callees. `--source` keeps the pairs whose call line matches, over the whole dump rather than a delta's pool, and
  counts as `unread=N` the pairs whose call line it cannot read.
- `edges selfpairs <edges.tsv> [<root>] [--sample N --tier T --seed S]`: the self pairs per confidence, those on an
  operand other than `this`, and a seeded sample with each call line.
- Keyed for a change that moves symbols: `edges rehomed` splits a delta by what moved at each site (`rehomed`,
  `relinked`, `rebound`, `only-added`, `only-removed`): a fold moves pairs from a declaration to its definition,
  which `delta` reads as added and removed, so sample `only-added` on its own. `edges edgenorm` keys on the caller,
  the site line and the callee, since a change that moves where a symbol starts reads in `delta` as all its calls
  removed and added; it sets a callee renamed at its file and definition line aside as `callee-renamed`.
  `edges bare` strips owners, for a change that gives a caller or callee an owner. `edges interact`
  takes two bases' deltas after a rebase and lists what the unit moves on one and not the other.
- `edges lost <base> <head> [min-tier]`: removed pairs whose callee's name no longer appears in head, the calls a change
  leaves unbound. `edges addedshape` tallies what added pairs reach by shape, which finds self-binding pairs a 30-pair
  sample misses. `edges acrosstrees` lists the directory pairs an added pair crosses, for a bind across vendored
  copies. `edges onlyin <has.tsv> <lacks.tsv> <out.tsv>`: rows of one dump absent from another. `edges passed` and
  `edges declsite` print a sampled pair's target line and the nearest line that writes the callee's name. `edges
  readpool` reads a pooled pair on a minified line.
- `edges unbound <base.tsv> <tip.tsv> [--show added|removed|moved --reason RE --sample N --seed S --root TREE
  --edges <base-edges.tsv> <tip-edges.tsv>]` keys two `unbound` lists by site (path, line, callee and receiver) and
  counts each move between reasons, `-` on the side where a site misses nothing, then samples the `--show` pool.
  `--edges` tallies the rows (a pair at one call line) `edges delta` removes and adds, by the reason their line misses
  with on the other side.
- `edges uncalled <defs.tsv> <edges.tsv> --kind K[,K...] [--sample N --seed S --root TREE]` counts per kind the
  definitions of a `defs` dump that no pair of the `edges` dump of the same revision, tree and languages calls, a
  self-call left out, and samples each kind's on its own.
- `edges ambiguous <base.tsv> <tip.tsv> [--sample N --seed S --root TREE]` joins two `ambiguous` dumps on the definition
  and counts the definitions whose ambiguous count moved, by direction (`up`, `down`, `from_0`, `to_0`), beside each
  side's sums. `--sample` prints each drawn definition's counts on both sides and the listed sites only one side lists,
  and `--root` their source lines. A definition with no row counts 0, so one that a change adds or removes reads
  `from_0` or `to_0`. `edges selftest` checks it over fixture dumps.
- `edges fields <base.tsv> <head.tsv> <root> [--show added|removed --field RE --top N]` keys each row a delta adds (or
  removes) whose line reads one field of `self` or `this` before the target's name on the caller's owner and that field,
  and counts the other rows apart (`no_field`, `mixed`, `unread`). It counts the files of the pool side's dump that
  declare each owner as a type: a key whose owner two or more files declare holds the pairs a same-named type could have
  answered.
- `edges reach <base.tsv> <head.tsv> <includes.tsv> [--show added|removed --root TREE --sample N --seed S --top N]`
  reads each pair of a C or C++ delta's pool against an `includes` dump of the pool's side: `same_file`, `reached`
  (the caller's file reaches the callee's through resolved includes), `via_includer` (a file that reaches the caller's
  file reaches the callee's, as a source file that includes the calling header) or `unreached`. With `--root` it reads
  the include directives of each unreached pair's closure and tallies those that resolved to nothing and whose spelled
  path names the callee's file or a file reaching it. `--sample` prints each class's pairs with their include chain,
  the includer that reaches, or the closure's count of unresolved directives and each one that would reach.
- `edges builds <base.tsv> <head.tsv> <root> [--show added|removed|moved --top N --property NAME=VALUE]`
  judges each C# row of a delta's pool against the builds its project configures: per configuration and target
  framework, the symbols `DefineConstants` and the SDK define, then each `#if` group of the call's and the target's
  files in three-valued logic. A file belongs to every project of the nearest directory holding one: `Compile` items
  are not read, only counted. A line scores 0 where no build compiles it, 2 where every build does, 1 where some may;
  `both` scores the call and the target in one build. A 1 holds a line some builds compile and others do not, a line
  behind a symbol the docs leave unsettled (`TRACE`, and the others its `--help` names), and a line behind a value or
  a condition the evaluation could not read, which the second line counts. A property no project file sets reads as
  empty, and the second line names eight such at most and counts the rest as `+N`: pass a command-line value the build
  scripts give with `--property`. Its `--help` lists the rules and the specification and documentation each comes from.

## Extractions

- `symbols extracts <base> <head> [--field F --sample N | --list]`: changed extractions per language and field.
  `--list` prints every file whose field changed, the only way to list them all.
- `symbols symdiff <extract-bin-base> <extract-bin-head> <root> <base.tsv> <head.tsv>`: symbols added, removed and
  renamed in the changed files; `--list removed | harness symbols orphans <extract-bin-head> <root>` keeps the removed
  ones the head no longer holds in their file. The bins are `dump one --bin extract --print-bin` per side.
- `symbols symfield` lists symbols whose one field moved in place, `symbols sigdiff` the moved signatures,
  `symbols usediff` the raw use records per side, `symbols collisions` the names held as both a Bash variable and a
  command, `symbols locals <extract-bin> <tree> <glob>...` the body-local symbols by language and kind, and `symbols
  structshape` local Rust structs by shape.
- `symbols rewritten <extract-bin> <root> [--sub F]... [--glob G]... [--rows] [--out F] [file...]` runs the bin over a
  file set, each file a `--sub` names read from a rewritten scratch copy: one run per candidate of a parse repair over
  the files that hold its shape, and one with no `--sub` for the base. `symbols selftest` checks which copy it reads.
- `symbols rowdiff <base.tsv> <head.tsv> [--kind K]... [--show added|removed|moved] [--sample N] [--seed S]` reads two
  `--rows` outputs of `rewritten`: per kind, the rows added, removed and moved, which receivers and fields moved, and
  each side's receivers with their bytes, the count and bytes a change that respells receivers states as its added work.
  A row keys on its line, so a rewrite that adds or deletes lines reads every later row of its file as removed and
  added.

## find_unused

- `unused list <kartta-mcp> <tree> <language,...> <out.tsv>` writes one row per listed definition; `unused draw <kind>
  <out.txt> <list.tsv>=<tree>...` draws a pooled sample with each row's source line and the word matches of its name.
  A delta says nothing of `find_unused`: a change that moves sites runs `unused list` on both sides and `comm`.

## Traps

- `delta` keys a pair on the qualified name, so a rename of `qualified_name` reads as pairs removed and added, and on
  file, name and line, so two namesakes on one line read as one: on `implementors` dumps, compare `wc -l` too.
- `delta --show added` lines hold a second `@` in their `was:` field, so a tally by `@ \S+` counts the old binding too.
- `pooled --sample` draws by pair, so one target can hold most of a pool: draw a second sample with `--target` and a
  negative lookahead. A sample from an old base holds only if the per-tier counts match on the new one.
- `pooled --show moved` reads `moved=0` for a change of access, since a `sites` row keys on it: draw from `--show
  added`. `pooled` piped to `head` dies on a broken pipe and leaves no `--out` file.
- A read that moves between misses shows in no `edges` or `sites` dump: compare two `unbound` runs with `edges unbound`,
  or count such reads in the `reason` line of `edges calls`. A file-scope call has no caller symbol, so only `walks`
  shows it, in a `file_scope` row of the definition it reaches: ask one name with `parity diffcall ... find_callers`.
- `symfield --field signature` reads `moved=0`, since it takes a field's first `Debug` line: use `sigdiff`.
  `usediff`, `symfield` and `symdiff` parse the `Debug` text, so they break when a record changes shape, and
  `extracts` hashes `Debug` text, field names included: a field rename moves every file with that field.
- A sampled pair is judged against the source: an added pair is right when the source holds the relation, a removed one
  when it does not (root `CLAUDE.md` `<answers>`). Save each classified sample under `<cache>/scratch/<branch>/`.
- A `sites` pair of a member use, `E.I`, is judged by member lookup in the static type, an `edges` pair by what can run;
  a row of another access, as `type`, keeps its own lookup. A member use names the member that lookup finds in the type
  its expression has (C# standard `expressions.md`:2089, as [ADR 3.248](/design-docs/adr/3.248-narrowed-receivers.md)
  reads it), so a use bound to an override below that type is wrong; a virtual call runs the most derived
  implementation for the value's run-time type (`classes.md`:2852), so a call pair to that override is right where the
  receiver's class can run it ([ADR 3.227](/design-docs/adr/3.227-receiver-class-dispatch.md)).
