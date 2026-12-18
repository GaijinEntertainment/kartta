# Search measured on commit subjects

`harness search subjects`: how near a search answer comes to the files a change touched, measured on the commits of a
history, where the subject states the task and the diff names the files.

## What it measures

- A commit is picked newest first, up to `--count` (30): no merge, a scope none of `--skip-scopes`, a parent, and 1 to
  6 changed source files outside tests, the source files being those the tree's configured languages claim in
  `lib/languages.py`. The question is the subject without its scope, a leading `[scope]` or a leading `word:` with no
  space.
- Each commit is asked on a fresh server over a shared clone of the tree checked out at the commit's parent, so no
  index outlives its commit and the measured tree is left as it was.
- A hit is a changed file among the first `--depth` (10) distinct files of the answer that `--tests` does not match.
  The files are read from the answer attributes `--file-attrs` names (`path` and `loc`) on the lines that open an
  element, each up to a trailing line or line range. An error answer adds no hit but stays in both totals, and the
  closing line counts it among the errors.
- Without a server command it prints the picked commits and their changed files, which shows a selection before any
  index is built.

## Traps

- A tree needs the history of `--range`: `harness setup trees` fetches only the pinned commit of a public tree it does
  not find, and leaves a checkout it finds as it is. On that one commit `HEAD` picks nothing, and a range naming a
  revision the checkout does not hold stops the command. Clone the repository whole and configure its path.
- An added file counts among the changed files, and the score reads only the paths an answer names, without checking
  them against the parent. A server that answers over the parent's tree, which does not hold an added file, does not
  name it.
- A history's own conventions move the figure: a vendored directory upgraded file by file, release bumps of one file,
  cherry-picks that repeat a subject, a trailing `(#1234)` in each subject. Narrow the walk with `--path` where the
  tree's own code sits apart, and name it beside the figure.
- `--range` is git's: `A..B` leaves `A` out. #1881's 30 commits and 60 files of `5144f613..1499ec02` are
  `--range 5144f613^..1499ec02 --path crates/`.
- The figures depend on the binary; name its commit beside them.

## Figures

`find_symbols` with `{"query": "{subject}", "limit": 200}`, `kartta-mcp` at `3381703b`, 30 commits per tree
(2026-12-17); a build at `664ad0ad` gave the same figures:

| Tree, commit, walk | Changed files hit | Commits with a hit |
| --- | ---: | ---: |
| kartta, `5144f613^..1499ec02`, `--path crates/` (Rust) | 9 of 60 | 8 of 30 |
| caddyserver/caddy at `23ef0d17ecbf` (Go) | 26 of 38 | 22 of 30 |
| pypa/pip at `4a5856756699`, `--path src/pip/_internal/` (Python) | 27 of 61 | 21 of 30 |

`task_files` with `{"task": "{subject}"}`, `kartta-mcp` at `a8417aac`, the same 30 commits per tree (2026-12-18):

| Tree, commit, walk | Changed files hit | Commits with a hit |
| --- | ---: | ---: |
| kartta, `5144f613^..1499ec02`, `--path crates/` (Rust) | 27 of 60 | 22 of 30 |
| caddyserver/caddy at `23ef0d17ecbf` (Go) | 35 of 38 | 28 of 30 |
| pypa/pip at `4a5856756699`, `--path src/pip/_internal/` (Python) | 40 of 61 | 25 of 30 |

On kartta every graph answers, so files of the other languages rank among the Rust ones: with `"languages": ["rust"]`
added, the same commits hit 29 of 60 changed files and 23 of 30 commits.
