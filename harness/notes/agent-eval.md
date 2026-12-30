# Agent evaluation

`harness eval`: what an agent configuration reaches when it prepares a real change, with and without an MCP server, and
whether it uses the code a repository holds for a need when it writes one.

## What it measures, and why it is built this way

A code-intelligence tool is worth something to an agent only when the agent does its work better with the tool than
without it. Reading a tool's answer back is not that work. So the flow does not ask an agent to explain code: it asks it
to prepare a change that was really made, and counts how much of that change it reached.

- **A question-answering benchmark measures the wrong thing.** One "explain this flow" question per well-known
  repository rewards a tool that returns a large block of source, and it has no check of the answer. In a trial on
  2026-12-11, each run's first query named the internal symbols of the flow before the agent had read a file: the model
  recalled them from training, so the task measured neither discovery nor navigation.
- **A task is a commit of the repository's own history.** Its parent is the checkout, so the code is real and the
  change is known to be possible. A repository the model never saw, or commits newer than its training, keep recall out.
- **The statement gives the intent and withholds the list.** The score counts what a correct implementation has to
  reach without being told. On 10 tasks of a private tree of about 30,000 files, the agent with no MCP server found
  every required file in 8 tasks when it read the commit's full message, and in 4 when it read the intent alone
  (2026-12-11, one run per task). A statement that lists the endpoints or fields to touch can make every arm score the
  same.
- **In a change task the agent is asked to stop before it writes code.** The prompt tells it to prepare the change and
  list the files it would modify, and the edit tools are denied; Bash is not, so this is an instruction and not a
  guarantee. Writing the change would add the model's coding skill to a measure meant for what the tool gave it.
- **In a reuse task the agent writes the change.** Whether it calls the code the tree holds or writes that code a second
  time shows only in what it wrote. The prompt tells it to implement the change and to commit, build and run nothing. It
  says nothing about looking for existing code, since that is what the task measures.
- **Every arm runs the same agent.** An arm differs from the baseline only in the MCP servers it adds, the setup that
  builds their index, and an optional instruction text. A difference between two arms belongs to all they differ in:
  an arm with a server and no instruction text shows the server, and the same arm with the text shows both.

## Arms

`[[arms]]` entries of the harness configuration; `config.example.toml` documents the keys.

- The baseline is an arm with only a name.
- A tool is usually two arms: its server alone, and its server with `instructions` set to the text its installer
  writes for the agent. The first shows what the agent does unprompted; the second shows the tool as its users run it.
  Take that text from the installer as it is. A text written for the evaluation measures the text.
- Give a server its root where it takes one. `kartta-mcp {root}` indexes at launch. A `kartta-mcp` given no root, as
  its argument or as `KARTTA_ROOT`, answers for the git repository that holds the directory it starts in, and a
  checkout holds the files of the task's parent commit with no `.git`.
- `setup` runs once per checkout, before any agent, so the time a tool takes to index is paid outside the runs. A
  setup that exits non-zero stops the command and prints the end of its output.
- A third-party server reads the checkout. For a private tree, turn its telemetry off and deny it the network in the
  arm's commands, as with `sandbox-exec` on macOS.

## Tasks

`eval mine <repo>` drafts a suite; a person finishes each task. It counts a commit's files without those `--ignore`
matches, so `--ignore '*.md'` keeps a commit of documentation alone out of the draft. The suite file of a private tree
stays outside the repository.

- **Cut the statement to the intent.** Keep what the change is for and where the product needs it. Remove every list of
  endpoints, fields, keys and files.
- **Sort the commit's files.** `required` keeps a file a correct implementation must modify. Move to `optional`:
  - a file whose edit is comments or documentation only;
  - a file that carries a product choice the statement does not state, as one endpoint among several that could take a
    new filter;
  - a file the commit changed for a reason of its own, beside the task.
- **Use `ignore` for what an agent may always list**, as tests and generated files: those paths leave every answer
  before it is scored, but for a path the task names in `required` or `optional`.
- A file an answer names outside `required` and `optional`, which no `ignore` pattern matches, counts as extra. Extra
  is reported beside coverage and does not lower it. It is a weak signal: an agent that also names the caller the commit
  forgot is right, and the count holds it against the answer. Read the extra files of a surprising row in `scores.json`
  before you conclude from them.

### Reuse tasks

A task with `expected` in place of `required` is a reuse task, and one suite may hold both kinds. `eval mine` drafts
change tasks only.

```json
{"id": "page-orders", "commit": "<sha>", "statement": "Let a caller page through the orders.", "expected": ["clampPage"]}
```

- **Take a commit whose parent holds the code** that meets the need.
- **State the need** and neither the name of that code nor that the tree holds it.
- **List in `expected` each identifier whose use counts**, as a function and the type that wraps it. A name that other
  code of the change could hold, such as `parse`, counts where it means something else.

## Running it

```sh
harness/harness eval mine <repo> --since 2026-06-01 --ignore '*_test.go' > suite.json   # then curate it
harness/harness eval run suite.json <out-dir> --arms base,kartta --runs 3
harness/harness eval score suite.json <out-dir>
```

- `run` checks each task's parent commit out once and clones it per arm, copy-on-write where the filesystem has it. The
  agent keeps Bash, so it can write into its checkout, which the runs of one change task and arm share. `run` ends with
  the files written in each checkout since its setup: a checkout it lists gave its later runs another tree. To run that
  task and arm again, remove `<out-dir>/trees/<task>/<arm>`, the `<arm>.ready` file beside it and the transcripts
  `<out-dir>/runs/<task>.<arm>.*`.
- Each run of a reuse task has a checkout of its own, `<out-dir>/trees/<task>/<arm>/<run>`, and the arm's `setup` runs
  in each. A run that did not finish starts again in a new one. `<out-dir>/runs/<task>.<arm>.<run>.diff` compares it
  with the tree as the setup left it, so it holds what changed since then, a file the arm's server wrote included. A
  file the run moved appears as removed and added.
- The prompt tells the agent to read and search nothing outside its checkout, as an instruction and not a guarantee. In
  a trial on 2026-12-11, 4 of 19 runs searched the whole disk for a directory by name, which can reach another copy of
  the repository that holds the answer. The report lists each finished run whose `Read`, `Grep`, `Glob`, `Bash` or edit
  calls named a path outside its checkout, with the count of such calls and the first outside path of each, up to five.
  `Glob` counts by its `pattern` too, `Grep` by its `path` alone. A `Bash` command counts by the absolute and `~` paths
  its text holds, `/dev/` aside, so a command that leaves the checkout another way goes uncounted, and a search pattern
  in a command that starts with `/` counts as a path: read the listed paths before you conclude.
- A run ends when its answer is written, and `run` then stops the processes the agent left. A shell left in the
  background would hold the run, and its place among the parallel runs, until the shell ended.
- `--no-memory-writes` adds to every arm's prompt that the agent writes to no memory, note store or knowledge base. Pass
  it when the client keeps a memory between runs, its own or a plugin's: what one run saves, a later run of the task
  reads. It is an instruction too.
- A run whose transcript holds a result, for a reuse run beside its diff, is not asked again, so a stopped `run`
  continues where it ended and more `--runs` add to the ones made.
- `scores.json` holds every task and arm scored in the out-dir. A `run` or `score` of some of them replaces the rows of
  those it grades and keeps the others' rows while their transcripts remain, and the report counts the kept rows by
  arm. A kept row was graded against the suite and the arms as they were then: after editing either, `score` every
  task and arm, and remove the transcripts of a task or arm they no longer name, whose rows stay while the transcripts
  do.
- One run per cell cannot separate two arms: compare them on several runs of several tasks.
- Screen a change of a tool or its texts with `--runs 2` or `3`, on a few tasks of one or two repositories. Take a
  larger sample only for a figure that will be published.

## Reading the report

- `coverage` is the required files found over the required files. A required file exists in the checkout: where a new
  file goes is the implementer's choice, so the files an answer would create are not scored.
- A task that every run of every arm covers fully separates no arm, and it pulls every arm's mean coverage towards 1.00.
  The report counts such tasks and names them after the arm rows, and each arm row gives its mean coverage over the
  other tasks beside the mean over all; it reads `-` when every task is such a task. A task some arm has no finished
  run of, or a run without a result, is not such a task.
- `own_calls` counts calls of the arm's servers, and the arm row counts the runs that made any: in a run that made
  none, the arm gave the agent only what it added to the prompt, its tool descriptions and its instruction text. Many
  such runs are a finding about the tool's description and not about its answers.
- `used the expected code` says that a line a reuse run added holds an `expected` name as a whole word outside a
  comment. It does not say that the use is right or that the change works, since nothing is built. Read the run's diff
  before you conclude, because the score reads lines and not the language:
  - it also counts an import nothing uses, a name in a string, a line or a file the run only moved, a second definition
    under the expected name, and a text file the arm's server wrote into the checkout during the run;
  - it reads a comment by `//`, `/*` or `#` before the name, or by `*`, `--` or `<!--` at the start of the line, so a
    name in a docstring or in a bare line of a block comment counts, and one after Python's `//` operator does not. A
    marker with no space around it, such as `#name` or `x()// name`, counts as code, and one inside a string starts no
    comment. An apostrophe that opens no string, as in a Rust lifetime, can pair with a later one and hide a comment's
    marker between them;
  - it misses a use through a wrapper or an alias the task does not list.
- The table of tools lists each tool of an arm's servers that the client offered or the agent called, over the change
  and the reuse tasks this `run` or `score` graded. A tool with 0 calls was offered and never chosen.
- `own tools called before the first edit` lists those of the arm's tools a reuse run called before its first `Edit`,
  `Write` or `NotebookEdit` call. `no edit call` says that the transcript holds no such call. The report does not tell a
  run that wrote through Bash from one that wrote nothing: read the diff. The order does not show that the answer led to
  the code: the transcript does.
- The report has no price. A run that follows another reads the prompt cache the first one wrote, so two equal runs
  differ in price. `tokens` sums the input, output and cached tokens of a run, which the cache does not change.
- A client that defers tool schemas shows the agent only the names of a server's tools until it asks for them. A
  server with many tools is then called less often. The run measures the client as its users have it.

## The environment

Every run has user and project settings off, which also removes the repository's own agent instructions: a
repository's instructions are written for the tools its authors used, and they favour those tools.

The flow does not build an isolated environment. That would need the operator's credentials, the client, each tool and
each repository carried into it. What the machine enforces system-wide stays loaded: managed settings, the plugins they
seat, and the servers those plugins bring. They are the same in every arm, and they are not neutral: a hook that runs on
each prompt costs more in an arm that takes more turns. The report ends with the client version, the plugins and the
other servers each run loaded, so a reader of the figures sees what was in the room.

## Self-test

`eval selftest` runs the flow over a throwaway repository with a stand-in for the `claude` command. It needs no
configuration, no network and no agent.
