# through probe

A reduction of the ADR 3.33 series difference: a Go callers answer whose `through` method is declared twice in one
package (a file and its copy beside it). It builds a stamped engine on a six-file fixture, applies one edit set,
refreshes, and compares the callers answer of `p.thing.Do` with two fresh builds.

```sh
P=$(harness/harness refresh through <kartta-checkout> <out-dir> | tail -1)
THREADS=4 $P <work-dir> <dc|c|dz> <named|whole>
```

`harness refresh through` writes the crate against the checkout's `kartta` and `kartta-languages` with its `Cargo.lock`
and builds it under `<out-dir>/target` (`CARGO_BUILD_JOBS`, default 4). `THREADS` caps the engine's build, 4 when unset.
One build and run takes 10 to 20 s, so a bisect over 1,150 commits takes about 2 minutes per side of each step.

- `dc`: delete `p/a.go` (sorts before the interface file) and copy `p/iface.go` to `p/iface.k1.go`.
- `c`: the copy alone. `dz`: delete `p/z.go` (sorts after) and the copy.

It prints the answer before, refreshed and fresh, then
`RESULT case=.. mode=.. refreshed_vs_fresh=SAME|DIFFERS fresh_vs_fresh=SAME|DIFFERS`. The fixture is written under
`<work-dir>/fx-<case>-<mode>`, removed and made again on each run.
