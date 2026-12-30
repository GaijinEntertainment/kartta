# kartta-mcp

An MCP server over the kartta engine. It holds the file index and the code graph of each repository root it indexes,
and answers an agent through tools over stdio.

## Install

```sh
cargo install --locked kartta-mcp
```

The build needs Rust 1.92 or newer, and a C compiler for the grammars.

## Connect a client

Claude Code, for every project of the user:

```sh
claude mcp add --scope user kartta -- kartta-mcp
```

Any other client launches the server from this command and these arguments:

```json
{ "command": "kartta-mcp", "args": [] }
```

Neither line passes a root. Without one, a call of the default tool set answers for the git repository of the directory
the client launched the server in, and builds that repository's index on first use.

## Standing instructions

When a client connects, the server tells the agent what each tool answers. These lines go in the agent's own standing
instructions, `CLAUDE.md` for Claude Code. They send its structural questions and repository searches to the compact
set's tools ahead of the client's built-in text search, file listing and shell:

```markdown
## Code navigation: kartta
- Follow the kartta MCP server's instructions for code navigation and search: its tools come before the built-in
  text search, file listing and shell grep, rg, find and ls.
- Read a file only for code no kartta answer has shown, or to change it.
```

These lines rely on the client loading the instructions the server sends when it connects. A client that does not load
them takes these lines instead, which name the tool for each kind of question:

```markdown
## Code navigation: kartta
- Who calls, uses, implements or imports a name or a file, and what an edit to it reaches: kartta find_usages,
  before any text search of the name.
- Whether one function reaches another, and through which functions: kartta find_call_path.
- Whether the repository already has code for a need, before you write it: kartta find_existing.
- Where a name is defined, and its code: kartta read_definitions by name; a file's outline: read_definitions with
  the file's path.
- Text that is not a name, such as a message or a key: kartta grep, in place of the built-in text search and shell
  grep or rg.
- File names and directory listings: kartta glob, in place of the built-in file listing and shell find or ls.
- Whether an index is built, building or failed: kartta index_stats.
- Read a file only for code no kartta answer has shown, or to change it.
```

Both blocks are written for the compact set, so a client of the explicit set leaves them out.

### Measured

On 2026-12-15, one model at one effort answered impact questions on three private repositories in 12 runs: two
questions a repository, two runs a question. Each question names a function or a type that a change alters. It asks
which files hold a function that reaches it within three levels of callers, tests and generated files left out. The
same agent answered them with the compact set and the first block above in its standing instructions, and without
kartta:

| Over the 12 runs | With kartta | Without kartta | Difference | Noise floor |
| --- | --- | --- | --- | --- |
| Tokens, in total | 0.96M | 2.47M | 61% fewer | 23 points |
| Seconds, mean a run | 12.8 | 31.6 | 60% fewer | 18 points |
| Tool calls, mean a run | 3.3 | 9.7 | 66% fewer | 27 points |

The noise floor is the larger spread between the two runs of one question in either setup, and every difference
exceeds it. The answers with kartta named measurably more of the affected files or the same number, depending on the
question.

With the compact set and no lines, 12 runs of the same questions took 0.89M tokens, 12.3 s and 3.1 calls a run, and
the block changed none of those figures by more than the spread between the runs of one question. The second block was
measured in its place too: 12 runs took 0.95M tokens, 13.1 s and 3.4 calls a run.

These figures come from one kind of question: what a change reaches, where the agent starts from a place in the code and
explores outward. On other work in the same repositories kartta did not save tokens. Reviewing an incomplete change took
30% fewer seconds and planning a change from its description 27% fewer, with token use inside the spread between runs.
Coding tasks started from the repository root, in which the agent named the files to change and made no edit, showed no
difference in tokens or time beyond the spread between runs; the runs with kartta named more of those files or the same
number, depending on the task, a difference inside that spread too. In all of these the agent reads the code it is
judging or changing, and kartta does not replace that reading; a harness that makes it read a file in full before
editing adds to it. kartta is still useful in that work: it shows the agent what a change touches, where it would
otherwise find out file by file.

The review and the plan were each measured on 2026-12-15 in 12 runs with kartta and 12 without, on the same three
private repositories, by the same model at the same effort. The review took a mean of 32.3 s a run with kartta against
46.3 s without, and the plan 38.5 s against 53.0 s. Both differences exceed their noise floors, 14 and 24 points. The
coding tasks were a smoke on the same day, by the same model at the same effort: one task in each of the three
repositories, two runs of each with the compact set and the first block above and two without kartta. Each task asked
for the files a change must touch, with edits denied. A run took a mean of 897k tokens with kartta against 876k without,
90 s against 111 s, and 26.8 tool calls against 16.7. The runs with kartta named more of those files or the same number,
depending on the task. Over the three tasks together, none of these differences exceeds the spread between the two runs
of a task. Nothing here measures other repositories or other models.

## Run

```sh
kartta-mcp [ROOT]
```

The server serves one of two tool sets for the life of its process, and `KARTTA_TOOLS` names which. In either set, a
`ROOT` argument or `KARTTA_ROOT` starts the build of that repository at launch. The process holds the indexes of up to
`KARTTA_MAX_ROOTS` roots and builds one at a time. Past that bound, a build drops a root whose build failed, else the
least recently asked root that is not building.

For `find_existing`, which both sets have, each build records the first words that document each definition, file and
directory on disk, beside the trigram index, or in the temporary directory when that index is off or in memory.

stdout carries protocol frames alone, and every diagnostic goes to stderr.

### The compact set

This is the default: seven tools with plain-line answers, for an agent that carries every tool it holds on every turn.

- `grep` and `glob` search file contents and paths.
- `read_definitions` reads the source of symbols by name, or the outline of a file.
- `find_usages` lists what calls, references, implements or imports a symbol or a file, each with its line.
- `find_call_path` shows whether one function reaches another, and through which.
- `find_existing` lists the code that may already serve a need described in three phrasings or more.
- `index_stats` shows the state of each index.

A query call answers for the repository that its `root` or an absolute path in its arguments names. Without either it
answers for the launch root, and without a launch root for the git repository of the directory the server was launched
in. Its answer names the repository it read. On a repository the server holds no index of, a query call starts the
build and waits for it, 15 minutes at most. `index_stats` neither starts nor waits for a build.

### The explicit set

`KARTTA_TOOLS=explicit` serves the explicit set: one tool per engine question with tagged-record answers, for a client
that builds its own functions on the server. `index_root` builds the index of a repository root, and every other tool
names the root it answers from. `index_stats` without a root lists every root the process holds. Until a build
finishes, `index_stats` answers that it is building, and every other query of that root answers an error saying so.
When a call names a root the process holds no index of, it answers an error that names the roots it holds.

An answer of the explicit set is an XML-like envelope written for a model: one root element named for the question,
counts as attributes, one record per line, and an attribute such as `truncated="true"` only where it applies. The path
searches answer plain paths instead, one per line. A path that holds a control character, or opens with a quote or a
parenthesis, is quoted and escaped as an attribute value is. So is such a `path: error` record in the `<failures>` of
`grep`. That way no record reads as the closing line in parentheses of a list that was cut. Where a cap, a depth limit
or a filter cut an answer, the answer says how much it left out.

### Following the tree

A built index follows its tree through the operating system's change notifications. The watch starts before the build
walks the tree, and the index refreshes itself from each change, those made while it was built included. `index_stats`
says whether the index follows the tree, or why not: `KARTTA_WATCH` turned it off, the inotify watch limit is too low
for the tree's directories, the notifications stopped, or the platform has none.

If the watch is off or misses a change, call `index_stats` with `root` set to the absolute path of one indexed
repository and `refresh: true`. It walks that repository, then reports its state and the refresh error count. An
ordinary query or status check does not ask for a refresh. In the explicit set, use `refresh` for the whole tree or for
named paths. Both sets read again only what changed, because every build keeps the change time of each file it read. A
query waits for a refresh that is under way.

### Settings

| Variable | Effect |
| --- | --- |
| `KARTTA_ROOT` | the repository to index at launch, when no `ROOT` is given |
| `KARTTA_CACHE_DIR` | a directory builds share per-file data through; `kartta` under the user's cache directory by default, none when empty |
| `KARTTA_CACHE_ENTRY_TTL_SECS` | the age in seconds past which a cache entry expires; a week when empty or `0` |
| `KARTTA_GREP_INDEX` | `memory`, `file` or `mmap`: where the trigram index that narrows `grep` lives; `mmap` by default, none when empty |
| `KARTTA_GREP_INDEX_DIR` | where a `file` or `mmap` trigram index lives; the temporary directory by default |
| `KARTTA_THREADS` | how many threads builds and queries run on; every core by default |
| `KARTTA_WATCH` | `off`, `0`, `false` or `no`: refresh on request only; the tree is followed by default |
| `KARTTA_MAX_ROOTS` | how many roots the server holds an index of at once; 4 by default |
| `KARTTA_UPDATE_CHECK` | `off`, `0`, `false` or `no`: ask for no newer release; on by default, and off when `CI` is set |
| `KARTTA_TOOLS` | `compact` or `explicit`: the tool set served; `compact` by default |

A server whose environment sets neither `KARTTA_CACHE_DIR` nor `KARTTA_GREP_INDEX` keeps a cache and a trigram index,
because every session pays for its build and an agent greps many times in one.

The cache is `kartta` under `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows, and `$XDG_CACHE_HOME` or
`~/.cache` elsewhere. Each build hashes the files it reads and keeps what it computed for them, shared by every
checkout and worktree a server indexes. On a 171,628-file C++ checkout the cache held 590 MiB, and a build that found
it warm took 5.8 s. Without it a build took 27-31 s, and so did the first build with it. On the 4.1 million files of a
macOS data volume the cache held 8.1 GiB, and the first build took 770 s against 615 s without a cache or an index. An
entry expires a week after the build that computed it and leaves once a later build rewrites its pack, so the cache's
payloads stay within about twice what its unexpired entries take. `KARTTA_CACHE_DIR=` (empty) turns the cache off.

The trigram index is a scratch file in the temporary directory. It is mapped and unlinked as it is created, so it
leaves nothing behind once the server ends and adds no footprint. While a build runs, it needs room there for about
twice the index. On the same C++ checkout the index held 117 MiB and cost the build no measurable time. It answered a
literal `grep` of the whole tree in 4 ms, against 3.4 s without it. A tree full of text files that are not source pays
for reading them: on the data volume a warm build took 276 s against 158 s, and the index held 3.7 GiB. A pattern with
no three-byte literal reads every file, with the index or without it. `KARTTA_GREP_INDEX=` (empty) turns the index
off.

### Update check

A server checks whether kartta released a newer `kartta-mcp` than itself. It asks `api.github.com` for the tag of the
repository's latest release: an HTTPS GET of `/repos/GaijinEntertainment/kartta/releases/latest` through the system's
`curl`. The request sends nothing about the user, the roots or their indexes. It goes out at most once a day per user
cache directory, which the servers of one user on a machine share. A server started within the day reads the answer
kept as `latest-release` in the `kartta` user cache directory instead.

When that release is newer, the first `index_stats` answer without a root ends with a line that names both versions
and the release page. In the explicit set the first `index_root` answer ends with it too, an error included. stderr
gets the same line.

The check runs beside the server and delays no answer. It gives up after 5 s. Without `curl`, a network, a reachable
proxy or a readable answer it says nothing. `KARTTA_UPDATE_CHECK=off`, or `CI` set to any value, turns it off.
