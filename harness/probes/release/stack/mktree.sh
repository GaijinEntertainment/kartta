#!/bin/sh
# mktree.sh <dir> <depth>: one file per language whose nesting a recursive walk over its syntax tree descends, and a plan
# <dir>/plan.jsonl that builds them, appends to each, and refreshes it by path. A shape that overflows a thread kills the
# process in the row left "running". Each segment asks depth 3, the wire's default before kartta #1141 made it required.
set -eu
out=$1
n=$2
mkdir -p "$out"
cd "$out"
rep() { awk -v n="$2" -v s="$1" 'BEGIN { for (i = 0; i < n; i++) printf "%s", s }'; }
{ printf 'package deep\n\nvar v = '; rep 'f(' "$n"; printf 1; rep ')' "$n"; printf '\n'; } >call.go
{ printf 'package deep\n\nvar w = '; rep '[]int{' "$n"; printf 1; rep '}' "$n"; printf '\n'; } >lit.go
{ printf 'package deep\n\nfunc f() {\n'; rep 'if a {' "$n"; rep '}' "$n"; printf '\n}\n'; } >block.go
{ printf 'export const v = '; rep '[' "$n"; printf 1; rep ']' "$n"; printf ';\n'; } >array.ts
{ printf 'function f() {'; rep 'if (a) {' "$n"; rep '}' "$n"; printf '}\n'; } >block.ts
{ printf 'const v = '; rep 'class extends (' "$n"; printf 1; rep ') {}' "$n"; printf ';\n'; } >class.js
{ printf 'int v = '; rep '(' "$n"; printf 1; rep ')' "$n"; printf ';\n'; } >paren.cpp
{ printf 'void f() {'; rep 'if (a) {' "$n"; rep '}' "$n"; printf '}\n'; } >block.cpp
{ rep 'namespace a {' "$n"; rep '}' "$n"; printf '\n'; } >ns.cpp
{ rep 'struct a {' "$n"; rep '};' "$n"; printf '\n'; } >cls.h
{ printf 'fn f() { let v = '; rep '(' "$n"; printf 1; rep ')' "$n"; printf '; }\n'; } >paren.rs
{ rep 'mod a {' "$n"; rep '}' "$n"; printf '\n'; } >mods.rs
{ printf 'v = '; rep '[' "$n"; printf 1; rep ']' "$n"; printf '\n'; } >list.py
{ printf '<?php\n$v = '; rep '[' "$n"; printf 1; rep ']' "$n"; printf ';\n'; } >list.php
{ printf 'v = '; rep '[' "$n"; printf 1; rep ']' "$n"; printf '\n'; } >list.rb
{ printf 'v = '; rep '{' "$n"; printf 1; rep '}' "$n"; printf '\n'; } >table.lua
{ printf 'x='; rep '$(' "$n"; printf a; rep ')' "$n"; printf '\n'; } >subst.sh
{ printf 'let v = '; rep '(' "$n"; printf 1; rep ')' "$n"; printf '\n'; } >paren.nut
{ printf 'let v = '; rep '(' "$n"; printf 1; rep ')' "$n"; printf '\n'; } >paren.das
{ rep 'a {' "$n"; rep '}' "$n"; printf '\n'; } >deep.blk
{ printf 'class a {'; rep 'if $a {' "$n"; rep '}' "$n"; printf '}\n'; } >deep.pp
: >plan.jsonl
printf '{"label":"build small","method":"build","params":{"stamps":true}}\n' >>plan.jsonl
for file in *.go *.ts *.js *.cpp *.h *.rs *.py *.php *.rb *.lua *.sh *.nut *.das *.blk *.pp; do
	printf '{"append":"%s/%s"}\n' "$PWD" "$file" >>plan.jsonl
	printf '{"label":"refresh %s","method":"refresh","params":{"paths":["%s"]}}\n' "$file" "$file" >>plan.jsonl
	printf '{"label":"outline %s","method":"outline","params":{"file":"%s"}}\n' "$file" "$file" >>plan.jsonl
	printf '{"label":"segment %s","method":"analyze_segment","params":{"file":"%s","depth":3}}\n' "$file" "$file" >>plan.jsonl
done
printf '{"label":"refresh whole","method":"refresh","params":{}}\n' >>plan.jsonl
wc -l plan.jsonl
