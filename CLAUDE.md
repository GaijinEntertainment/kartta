# kartta

A code graph engine built from public Rust crates: a filesystem walk, a repository file index, and a path scorer. Each
crate is published to crates.io and must stay useful on its own. The target is a tree of three million entries or more,
so cost per entry is the design pressure on every surface.

<performance>

- kartta must be as fast and as memory-efficient as possible. Treat a change that costs time or memory on a large tree
  as a defect unless the change states the trade and why it pays.
- The best code is code that does not exist.
- The fastest code is code that is not executed.
- Memory that is never allocated occupies the least.
- The best change deletes code, because it shrinks what has to be supported later.
- Measure structural work — the walk, the index, refresh, watch, graph storage — on a large real tree whose size holds
  still between runs: one large repository, or a fixed directory of several. State the tree's entry count beside each
  figure. Never measure on a whole volume or a home directory: it grows between runs, so two figures on it do not
  compare, and a whole-engine build of it does not finish. A small fixture hides costs that only appear at scale: a cost
  that is 2% of a build on 66k entries can be half of it on 1.4M.
- Measure a change to one language's extraction or resolution on real repositories that hold that language, not on the
  multi-million-entry trees.
- Profile before optimizing. CPU: `samply`, or macOS `sample` for a text call tree. Memory: `dhat` as the global
  allocator of a scratch harness outside the repository, and `/usr/bin/time -l` for peak footprint.
- Decide a design choice by measuring the candidates built, each tuned before the comparison, never by an estimate. A
  fix for one issue builds the candidate its root cause points to first, and a second only when the first misses its
  bar.
- While a call stays under ~1 s, memory and simplicity outrank speed, and a sub-millisecond difference decides
  nothing. Check each candidate's worst case against 1 s before ranking it on memory.
- The 1 s bar binds a call whose work an index, a limit or a cap bounds. A call whose answer needs work that grows
  with the tree, such as a search for a rare pattern the content index cannot narrow, may pass it. The change or issue
  then names what makes the work grow, shows that the call repeats none of it, and states the measured time with the
  tree's entry count.
- Report every candidate on every measured row in absolute units (ms, MB). A ratio goes beside the values, never in
  place of them.
- Take no time or memory figure inside a Linux container on a macOS host: its filesystem sits in the VM's memory, so the
  figure describes neither Linux nor macOS. Use such a container for clippy and tests only.
- `cargo run --release --example probe -- <path> [query]` indexes a real tree and times the build and a path query.

</performance>

<answers>

- kartta answers LLM agents first. Design every answer, a failure included, to carry the most useful facts the engine
  already holds, so the agent can choose its next call without guessing.
- An answer that leaves something out says so, and says how much wherever the engine can count it without extra work: a
  cap, a depth bound, a collapse or an exclusion reports what it turned away. A partial answer without that reads as a
  complete one.
- A fact that costs extra work per call is a performance trade under `<performance>`; state it as one.
- Judge a change to the graph's edges by coverage and correctness together. Count the edges it adds and removes, which
  is the coverage it moves. Classify a random sample of 30 edges from each side (all, when fewer) against the source: an
  added edge is right when the source holds the relation, a removed one when it does not. Apply the change when about
  90% or more of each side is right, a side with no edges meeting the bar; below that, build two or three other
  implementations of the approximation and take the best, binding at a lower confidence tier where it stays below the
  bar. A false edge costs the agent one read; a missing edge leaves it blind.

</answers>

<autonomy>

- Carry out your own recommendation, and report it afterwards, when a later commit or a reopened issue can undo it: a
  design choice, the scope of an issue, an issue closed on its evidence, the next item of a backlog the user gave.
- Ask before you reverse a decision the user made, before you act in a repository the user did not name for the work,
  and for what only the user can supply.
- Merge a pull request of a unit or of Dependabot without asking once every commit passed its review and `ci-ok` passed.
  Wait for the user's approval when it changes the root README, or another README beyond the sentences about the
  behavior it changes, and for the answer when an open question to the user covers it.
- The manager of a unit force-pushes its unmerged `unit-*` branch without asking, to amend a commit that breaks CI or
  that a review refused. Never force-push `main` or another author's branch.
- Finish another author's pull request on that pull request, so that it is the one merged: push the added commits to its
  branch, or ask the author to allow maintainer edits. Never land a substitute and close theirs. Read a pull request
  again right before an action that closes it.
- Once the user ordered a release, run it end to end as `RELEASING.md` orders it, the tag included. Only the approval of
  its public documents and the first publish of a new npm package need the user.

</autonomy>

<tracker>

- Take the next issue of the area the user names by age and impact together. For each open issue of the area, add the
  number of those that are older to the number of those that count more wrong and missing results in total on public
  trees; an issue without a count counts zero. Take the lowest sum, and the older issue on a tie.
- Set no milestone and use no project board.
- File each defect or follow-up a change leaves open as an issue here, without asking, with its count on the public
  trees. This is the approval the `the-workflow:task-creation` skill waits for.
- Check each claim before you file it: read each function, path and count it names, and run one control that the claimed
  cause predicts behaves differently. An agent's report is a claim, not evidence.
- Accept a limit of the answers in an ADR only when it does no more than lose results and the ADR gives its count on the
  public trees. A limit that can give a wrong result, or that has no count, gets an issue, which the ADR links. Close an
  open issue whose behavior an ADR accepts under this rule, and name the ADR. A cost in time or memory is a trade, which
  `<performance>` covers.
- Label the issue with the crates or scopes it concerns, and with `hitl` when it needs a human.
- File only kartta's own work. Work in another product goes to the user.

</tracker>

<capability-map>

- `crates/kartta-walk` — parallel traversal and the tree it discovers. The entry model, ignore semantics, path lookup
  and queries belong to the consumer, through the caller's `Policy`.
- `crates/kartta-fs` — the repository file index: ignore rules, the snapshot, and every query answered from it.
- `crates/kartta-fuzz` — the path scorer.
- `crates/kartta-languages` — every language kartta ships, as one set and as a selection by name. A new language crate
  joins it.
- `crates/kartta-legend` — what documents each definition, and the search for existing code by it. It reads the graph
  and adds nothing to it.
- `crates/kartta` — the engine's entry point. It carries no API.
- `harness/` — the evaluation harness and the process of a unit, which is one issue or defect fixed on its own branch.
  Follow `harness/process.md` in a session that hands units to agents.
- `design-docs/adr/` — one decision per file, indexed in `design-docs/ADR.md`. Read the ADR that covers an area before
  changing how that area behaves. The index is imported below on purpose, so every session sees each decision in force
  before it proposes an option an ADR settled.

</capability-map>

<adr-index>
@design-docs/ADR.md
</adr-index>

<constraints>

- Pin every version the build uses: the Rust toolchain, each GitHub Action by its full commit SHA with the tag in a
  comment, and dependencies through the committed `Cargo.lock` under `--locked`. Never depend on `latest`, `stable` or
  another moving tag.
- Do not name or cite a predecessor implementation this code was ported from, in any file, commit message or ADR. State
  the behavior and its reason directly.
- Put no non-public path, file name, identifier, code line or tool output of a private tree in anything that leaves this
  machine: a commit, an issue, a pull request, a comment, an announcement. Write how many such places there are instead,
  and name the tree by the `public_name` the harness configuration gives it, or as "a private tree". Before you send
  such a text, read it for any of these, and run `harness/harness leak check <file>` over it where
  `harness/harness config check` finds a configuration.
- Never present kartta as better than a named tool in public text. State kartta's own measured figures, each with the
  kind of work it was measured on.
- Before reporting work that changes a hot path's cost landscape as done, compare its time and peak memory against
  `main` on the same tree, the one `<performance>` names for that kind of work. The landscape changes with a new stored
  structure or field, a new pass, a step whose complexity changes, or a new allocation or parse per item on the build
  path. Any other change states its added work instead: more records of an existing kind as their count times their
  size, and other work in one line.
- A claim about how a language behaves comes from that language's compiler or specification, read or run, and cited.
  Memory, kartta's own behavior and an issue's text are not evidence. A source that does not settle the claim is stated
  as unsettled.

</constraints>
