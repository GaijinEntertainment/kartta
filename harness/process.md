# Run a kartta unit

The `the-coder:Engineering Manager` output style sets how a session shapes, briefs, verifies and rules. This file adds
what a kartta unit needs. Select that style before the first unit, because the repository's settings start a session in
`the-coder:Software Engineer`. The `the-coder:coder` agent makes the change by `harness/brief.md`, and the
`the-coder:verifier` agent proves it by `harness/verify.md`. They are two agents because one that chose a rule reads its
own samples by that rule, and a wrong reading then passes its own proof.

## Shape

- Run `git fetch origin`, then create the worktree:
  `git -C <checkout> worktree add -b unit-<n> <worktrees>/unit-<n> origin/main`, or from the commit a stacked unit
  builds on, which its prompts then name as the base.
- Read the issue with its comments, and ask the kartta tools its reproduction with the new worktree as `root`. Where
  `main` already meets the issue, close it with the input that shows it and remove the worktree. Send `kartta-explorer`
  when the answer needs a build or a measurement.
- Put the fix at the cause that the issue shares with others, and close each other issue whose acceptance criteria the
  unit's proof covers.
- Turn each acceptance criterion into one check: a command or a tool call on the issue's files, and the answer it gives.
- Run one unit per language at a time. Units that all edit `crates/kartta-graph` name each other in their prompts.
- Size the batch from the machine, never from a fixed count: the core budgets N of the running units fit together in the
  cores that everything else leaves free. Count a unit that waits for a review too, because its next build takes its N
  back. While they fit, start the next unit that overlaps no running one, a dependency bump or a chore included.
- Give each new ADR a number no other running unit holds. The number is final at landing.
- The section **Hard rules** of `harness/brief.md` binds you as well, but a review's output goes to files as the
  `kensai-local` skill redirects it. Your own builds keep to the brief's **Machine budget**.

## Brief the coder

The prompt sends the coder to `harness/brief.md` of the main checkout, to read whole before any other step, and holds
what differs per unit:

<example>
Follow D:/src/kartta/harness/brief.md; read it whole first.
Request: https://github.com/owner/kartta/issues/1745, its comments included. "Bind no namesake for a Python call on a
module that defines no attribute of the name."
Decisions: a module with a `__getattr__` keeps its bindings (manager).
Done, on the issue's files:
- `find_callees {"name":"plain_call"}` lists no `Sock.dup`.
- `find_callees {"name":"helper_call"}` still lists `native_mod.helper`.
- No other language family moves.
Where: worktree D:/src/kartta-wt/unit-1745, branch unit-1745, base 87953e85. Commit each finished step.
Boundaries: C# unit 1866 edits crates/kartta-graph/src/calls.rs at the same time. #1760 is out of scope.
ADR number: 3.292.
Core budget N = 3. Host: Windows, without zsh and python3: run the gates of .claude/rules/rust.md as cargo commands, and
build the harness's Rust bins with cargo.
</example>

## Brief the verifier

- The prompt sends the verifier to `harness/verify.md` of the main checkout, to read whole before any other step. Beside
  what the output style asks for, it names the commit to verify, N, the host as the coder's prompt does, and the rows
  the change owes. Each row says which change owes it; a doc or an ADR change owes none.
- A side of a sample below the bar goes back to the coder with its wrong rows, for the two or three other
  implementations the root `CLAUDE.md` `<answers>` asks for, the best of them bound at a lower tier where it stays
  below.

## While units run

- A status of a running unit names what the unit waits for, and since when. When two statuses in a row name the same
  wait, find its cause before the user asks.
- When review rounds keep finding real defects in a commit, check whether it holds more than one change. Have it split
  before the next round where its parts stand alone.

## Review

- While the verifier runs, start round one of `kensai-local review --commit <sha>` on each commit, as the `kensai-local`
  skill sets it. `--commit` reads the tree at that commit, so give a code commit's round a `--message` with the commit's
  own message and a line that names the `[adr]` commit after it.
- Rule on the verifier's findings and the review's together. Send a review finding you cannot settle from the diff to
  the verifier, which proves or refutes it.
- Answer each review thread with your ruling. After a fix, continue the review on each commit whose
  `git patch-id --stable` changed, until a round asks for no change; a commit with an unchanged patch keeps its verdict.
  A fix that changes source after the verifier checked the commit goes back to the verifier for the rows it can move.
- `review cancel` leaves the cancelled session as the tip of its chain: continue from it.

## Land

- Run `git fetch origin`, rebase the branch on `origin/main`, give its ADR the next free number, and run clippy and the
  tests of every crate it reaches on the result. A conflict outside `design-docs/ADR.md` goes to the coder of the
  branch. A unit stacked on another's branch lands after it: `git rebase --onto origin/main <parent tip>` moves its own
  commits alone.
- A commit the rebase changed beyond its context lines and its ADR number goes back to the review, and to the verifier
  for the rows it can move. So does a figure that a change on `main` since the base can move.
- File the issue of each limit that the root `CLAUDE.md` `<tracker>` keeps an ADR from accepting, and have the coder put
  its link in the ADR before the push.
- Write the PR text to `<work>/pr/<branch>.md`: the title on the first line, in the imperative, the crate labels on the
  second, comma-separated with no spaces (`adr` alone where only ADRs change), then the body. The body holds the problem
  and the fix, why this rule won over the candidates the coder built, `## Testing` with the verifier's figures and their
  base, `## Cost` in absolute units, or in one line the work the change adds, and `## Boundaries` with what stays open
  or wrong. A `Closes #<n>` for each issue the unit closes comes last, or `Refs #<n>` where an acceptance criterion
  stays open. Run `rumdl fmt` and `rumdl check` on it with `--config <checkout>/.rumdl.toml --disable MD041`.
- `harness leak check <work>/pr/<branch>.md` and `harness leak check --git <checkout> origin/main..<branch>` find
  nothing. Then push and open the PR.
- When a commit breaks CI, amend that commit and force-push the branch in place of adding one, so that every commit on
  `main` builds. An amended commit goes back to the review and the verifier as a rebased one does.
- Merge with `harness land pr <pr> <branch> <issue>...`, which does not wait for CI: run it once `ci-ok` passed,
  within the root `CLAUDE.md` `<autonomy>`.
- File each defect the reports name and no issue holds, with its evidence, through the `the-workflow:task-creation`
  skill, as the root `CLAUDE.md` `<tracker>` says. Fold the harness feedback files into the harness, or file
  an issue for a gap that needs work of its own, then delete them.
