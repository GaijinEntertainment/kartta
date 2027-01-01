---
paths:
  - "**/*.rs"
  - "**/*.ts"
  - "**/*.go"
---

<line-width>

- Keep each line of a Rust, TypeScript or Go file at 120 characters or fewer, comments and strings included: no
  formatter holds that limit everywhere, and CI refuses a longer line.
- Before you report a change as done, run the check of CI. It prints nothing on a clean tree:
  `git ls-files -z -- '*.rs' '*.ts' '*.go' | LC_ALL=C.UTF-8 xargs -0 grep -nE '^.{121,}' --`

</line-width>
