# Search measured on questions

`harness search questions`: whether a search finds the package or the file that already solves a stated problem,
measured on questions with several phrasings each.

## What it measures

- A question states a problem in words the tree need not hold, and names the places that solve it. Its phrasings are
  what an agent that knows the usual terms would ask instead.
- A place is the directory of a file the answer names, for a language whose package is a directory, or the file itself.
  The rank of a question is that of the first distinct place of the answer that meets what it expects, and the figures
  are the questions at rank 1, within 5 and within 10.
- Paths `--tests` or `--leave-out` match take no place, so a list with test code in it is not charged for it. Name both
  beside a figure.
- An answer of elements is read by the attributes `--file-attrs` names, as `search subjects` reads one, and a plain
  answer by the `path:line` that a line opens with. An indented line is documentation and names no place.
- Each set runs on one server, whose index is built before the first call, so the ms of the first call are those of what
  that call builds for itself.

## Traps

- A server of the compact set lists no tool that builds an index, so pass `{root}` as its argument: the launch builds
  the index and the command waits for it.
- A limit below ten places cannot hit within 10. `find_symbols` and `task_files` are asked for 200 rows, since many rows
  fall in one place.
- The questions decide the figure as much as the search does. A weight fitted to one set loses on another, so keep a set
  on trees the ranking was not tuned on.

## Figures

The 12 questions of issue #2200 on the Go standard library at 1.27.3, `--tests` at its default,
`--leave-out '(^|/)(internal|cmd|vendor)/'`, `kartta-mcp` at `01981a59` (2026-12-28):

| Call | First | Within 5 | Within 10 |
| --- | ---: | ---: | ---: |
| `find_symbols` with `{"query": "{phrasings}", "limit": 200}` | 7 | 12 | 12 |
| `task_files` with `{"task": "{phrasings}", "limit": 200}` | 5 | 7 | 9 |
| `task_files` with `{"task": "{question}", "limit": 200}` | 2 | 2 | 4 |
