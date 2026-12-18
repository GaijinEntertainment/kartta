# Private trees, the leak check and landing

`harness leak` and `harness land`.

## Private trees

A configured tree with `private = true` is measured like any other and never named outside the machine. Its keys say
which of its paths are published, if any (`config.example.toml` documents them), and `public_name` gives the name
public text may use with a count; without one it is "a private tree". `setup` never fetches a private tree.

## The leak check

- `leak check <file>...` prints each line that names a private tree, and `leak check --git <repo> <range>` checks a
  range's commit messages and the lines its diff adds; exit 1 on any hit. A line is a hit when it holds a word of
  `leak.words` or a private tree's directory name or configured `name` other than its `public_name` (case-insensitive
  whole words), a path or directory a private tree holds outside what it publishes, a
  source file name longer than eight characters only its closed part holds, or, inside backticks, an identifier of six
  or more characters with a capital letter that only a private tree declares (a Go top-level `func` or `type`, or a
  TypeScript `export` declaration). A path that exists in a private tree on disk, outside what it publishes and its
  third-party code, is a hit at check time. A directory that holds a published path, a published prefix's parent
  included, is published whatever else it holds. Where a private tree names its `public_copy`, a path under a
  published prefix is published only when the copy holds it, and the copy counts as a public source; file names and
  identifiers keep the prefix rule.
- A clean run prints `clean: <n> lines read, <m> private trees checked` on stderr, and a run with hits
  `flagged: <hits> of <n> lines read, ...`, so a clean pass tells itself apart from a run that checked nothing; stdout
  holds only the hits. A private tree whose `path` is not a directory stops `leak check` and `leak lexicon` with a
  message naming the tree, before any text is read: the check cannot see that tree's names. Two private trees whose
  `name`s match up to case stop them the same way.
- The lexicon is built from the private trees into `leak.lexicon` (`<cache>/leak-lexicon.json`) on first use and again
  whenever the committed tree of a private tree or a public source, the configuration it reads, or the check's own code
  differs from the one it was built with; `leak lexicon` builds it by hand, which an uncommitted change or a tree
  outside git needs. A name the public sources define (the checkout's `crates` and `bindings`, plus
  `leak.public_sources`) is public; a test fixture is not, because it can copy a private name. `leak.allow_files`,
  `allow_paths` and `allow_names` let plain nouns through, and `LEAK_ALLOW` holds words to let through for one run.
- A tree's directory name or `name` that a public source also holds as a whole word would flag public text, so the
  check leaves it to `leak.words`. The closing line counts such names and names none, so it can be quoted:
  `; <k> tree names left to leak.words`. `--why` lists them on stderr, on the line before the closing line.
- It reads code outside backticks as prose and cannot see a private fact in plain words: read what it passes.
- `--threads N` on `leak check` and `leak lexicon` runs ripgrep, which a lexicon build runs over the public sources, on
  N threads; without it, ripgrep's default or the file `RIPGREP_CONFIG_PATH` names sets the count.
- `leak check --why` writes beside each token what holds it: `leak.words`, a tree's name, a closed file name or an
  identifier only a private tree declares, each with its tree, or for a path the rule that closes it (`closed_dirs`,
  outside `public_prefixes`, `closed_vendor`, or not in `public_copy`) with its tree and the subroot the text writes
  it from.
- `leak diff <rev-a> <rev-b> <check arguments>` runs the check as two revisions of the configured checkout hold it,
  or as a checkout directory holds it on disk, over the same text, and prints each hit line only one side prints,
  prefixed `-` for the first and `+` for the second; exit 1 when they differ. Each side builds its own lexicon beside
  `leak.lexicon`, so the check's own stays as it was. Each side's closing line goes to stderr, an older revision's
  tree names reduced to their count. A side that ends without its closing line, as a revision that
  refuses the configuration does, stops the diff with exit 2.
- `leak selftest` runs the check over throwaway private trees under a temporary directory, each case with a
  configuration of its own, and checks its exit status and output.
- `leak scratch [--tree <key>=<value>]... [--leak <key>=<value>]... <file>[=<text>]... -- <check arguments>` builds one
  such tree and its configuration from a file list and runs `leak check` over the arguments after `--`, to reproduce
  what the check does without a private tree; `leak scratch --help` says where each file lands.

## Landing

- `land pr <pr> <branch> [<issue>...]` merges a pull request of `kartta.github` by rebase only when the configured
  checkout is on `main`, `<branch>` is the PR's head, its `ci-ok` check passed, and `leak check` finds nothing in its
  title, body, commit messages and added lines; a diff that cannot be fetched stops it. After GitHub reports it MERGED,
  it removes `<worktrees>/<branch>` and the local and remote branch, then fast-forwards the configured checkout, and
  prints each named issue's state and board status; a remote it cannot read stops it.
  It moves nothing on the board: a closed issue it prints as `In Progress` is moved by hand.
- A Dependabot branch's text quotes release notes, so `land pr` lets the words of `leak.allow_dependabot` through for
  it.
