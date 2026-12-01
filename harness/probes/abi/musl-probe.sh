#!/bin/sh
# Runs inside rust:1.99-alpine with the scratch directory mounted at /w: links stackprobe.c against the musl archive and
# runs the wire's methods on a thread of musl's default stack, the stack a cgo thread gets there, with an 8 MiB control.
# Since ADR 4.76, kartta_call runs each method on a thread of 8 MiB of its own, so that thread holds only the caller's
# share; the method's own depth shows only on a checkout before that rule.
set -u
apk add --no-cache gcc musl-dev >/dev/null 2>&1
# The link line the Go binding's cgo directives give on Linux, static as a musl Go binary links.
cc -static -O1 -g -I/w/src/crates/kartta-ffi/include /w/stackprobe.c /w/target-musl/release/libkartta_ffi.a -lm -ldl -lpthread \
    -o /tmp/stackprobe || exit 1
echo "linked static with the Go binding's -lm -ldl -lpthread"
TREE=/tmp/tree
mkdir -p "$TREE"
cd "$TREE"
cat > small.go <<'EOF'
package main

func helper() int { return 1 }

func main() { println(helper()) }
EOF
# One file whose nesting a walk over its syntax tree descends: a JSON-like literal in Go, and in TS and C++.
awk 'BEGIN { n = 4000; s = "package deep\n\nvar v = "; for (i = 0; i < n; i++) s = s "f("; s = s "1"; for (i = 0; i < n; i++) s = s ")"; print s }' > deep.go
awk 'BEGIN { n = 4000; s = "export const v = "; for (i = 0; i < n; i++) s = s "["; s = s "1"; for (i = 0; i < n; i++) s = s "]"; print s ";" }' > deep.ts
awk 'BEGIN { n = 4000; s = "int v = "; for (i = 0; i < n; i++) s = s "("; s = s "1"; for (i = 0; i < n; i++) s = s ")"; print s ";" }' > deep.cpp
cd /

run() {
    label="$1"
    shift
    /tmp/stackprobe "$@" 2>/tmp/err >/tmp/out
    code=$?
    printf '%-30s exit %-4s %s\n' "$label" "$code" "$(tail -1 /tmp/out | cut -c1-150)"
}

STAMPS='{"stamps":true}'
for stack in 0 8388608; do
    echo "=== one changed file, stack $stack (0 is the libc default)"
    for file in deep.go deep.ts deep.cpp small.go; do
        run "refresh $file" "$TREE" "$stack" refresh "{\"paths\":[\"$file\"]}" "$STAMPS" "$TREE/$file"
    done
done

echo "=== every query over this repository, stack 0"
REPO=/w/src
run stats "$REPO" 0 stats '{}'
run callers "$REPO" 0 callers '{"name":"build","depth":6}'
run callees "$REPO" 0 callees '{"name":"build","depth":6}'
run call_path "$REPO" 0 call_path '{"from":"build","to":"insert"}'
run references "$REPO" 0 references '{"name":"Engine"}'
run definitions "$REPO" 0 definitions '{"name":"build"}'
run sources "$REPO" 0 sources '{"name":"Engine"}'
run search "$REPO" 0 search '{"query":"build the graph"}'
run implementations "$REPO" 0 implementations '{"name":"Language"}'
run dead_code "$REPO" 0 dead_code '{}'
run resolution "$REPO" 0 resolution '{}'
run outline "$REPO" 0 outline '{"file":"crates/kartta/src/engine.rs"}'
run dependents "$REPO" 0 dependents '{"file":"crates/kartta/src/engine.rs"}'
run analyze_segment "$REPO" 0 analyze_segment '{"file":"crates/kartta/src/engine.rs"}'
run analyze_change "$REPO" 0 analyze_change '{"regions":[{"file":"crates/kartta/src/engine.rs"}]}'
run list "$REPO" 0 list '{"depth":0,"limit":0}'
run glob "$REPO" 0 glob '{"globs":["**/*.rs"]}'
run fuzzy "$REPO" 0 fuzzy '{"query":"engine"}'
run grep "$REPO" 0 grep '{"patterns":["fn build"]}'
run "refresh whole" "$REPO" 0 refresh '{}'
