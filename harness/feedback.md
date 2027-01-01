# Harness feedback

Every kartta agent writes down where the evaluation harness fell short before its final message. The manager then
fixes the harness once, so that later agents do not write the same tool again. The evaluation harness is every tool and
procedure that measures or compares a change: `harness/` (`harness parity`, `harness dump`, `harness edges`,
`harness refresh` and the rest), the wire probe, perf runs, reader tests, fixtures and gate worktrees.

## The file

- Write one file in `<work>/harness/` (the configuration's `paths.work`), named after your branch: `unit-374.md`. An
  agent with no branch names it after the issue or the topic of its prompt: `explore-206.md`. One file per agent,
  because several agents finish at the same time.
- A continuation of an earlier agent's unit appends a section to the file that the earlier agent wrote.
- Write it before your final message, and name its path in that message. A verifier writes no file: it puts the same
  content at the end of its report, and the manager files it.

## What it holds

- **Used:** the harness tools you ran.
- **Missing or wrong:** each gap, one per bullet: what the proof needed, what the harness lacked or did wrong, and what
  the gap cost you in wall-clock time.
- **Wrote instead:** each script, harness or binary you wrote to fill a gap: its path, its usage line and what it
  outputs. Copy one that another unit could use to `<work>/tools/<topic>/` first, and give that path, since a scratch
  directory is deleted once its unit lands. The manager files an issue for the gap or folds the script into the shared
  harness, then deletes your feedback file.
- Where the harness held everything that your work needed, one line says so and names the tools you ran.

The example shows the form. Its tools and paths are illustrations, not an inventory of what exists.

<example>
# unit-375

## 2026-10-24

- **Used:** `harness dump one --bin edges --language cpp` on a private tree, `harness edges delta --sample 30`,
  `harness parity answers` and `compare --mask ambiguous`.
- **Missing:** a count of the files whose repair scanned their braces. The proof needed it to show the repair runs on
  few files, and no bin reports what the repair did. About 40 minutes to write.
  - **Wrote instead:** `<work>/tools/brace-scans/scans.rs`, usage `scans <root>`, built against a
    copy of `kartta-lang-cpp` with a counter in `repair.rs`. One line: files scanned, files repaired.
</example>
