#!/usr/bin/env bash
# usage: harness gates ci-step <workflow.yml> <job> <step-name-regex> <checkout>
# Runs one `run` step of a GitHub workflow in <checkout>, in the step's working directory, under the shell flags the
# runner gives it, with the workflow's, the job's and the step's `env`, the nearer one winning, and exits with the
# step's status. The step's `working-directory` and `shell` fall back to the job's `defaults.run`, then the workflow's.
# `shell: bash` runs as `bash --noprofile --norc -eo pipefail`, and a step that names no shell as `bash -e`, without
# pipefail. A step whose text or env holds a `${{ }}` expression is refused, since only the runner can expand it. Shows
# that a new CI check fails at a base and passes at a tip before the PR runs it.
set -euo pipefail
(( $# == 4 )) || { sed -n 2p "$0" >&2; exit 64; }
workflow=$1 job=$2 pattern=$3 checkout=$4
# Prints the step's directory and shell, then its env as NUL-separated KEY=VALUE pairs, then its run text, each part
# NUL-ended.
parts=$(ruby -ryaml -e '
  doc = YAML.load_file(ARGV[0])
  steps = doc.dig("jobs", ARGV[1], "steps") or abort "no job #{ARGV[1]}"
  found = steps.select { |s| s["run"] && s["name"].to_s =~ Regexp.new(ARGV[2]) }
  abort "#{found.size} run steps of #{ARGV[1]} match #{ARGV[2]}, not one" unless found.size == 1
  step = found[0]
  env = [doc["env"], doc.dig("jobs", ARGV[1], "env"), step["env"]].compact.reduce({}, :merge).map { |k, v| "#{k}=#{v}" }
  fallback = lambda { |key|
    step[key] || doc.dig("jobs", ARGV[1], "defaults", "run", key) || doc.dig("defaults", "run", key)
  }
  dir = fallback.("working-directory") || "."
  abort "the step holds a ${{ }} expression" if ([step["run"], dir] + env).any? { |t| t.include?("${{") }
  print [dir, fallback.("shell").to_s, *env].map { |t| t + "\0" }.join, "\0", step["run"]
' "$workflow" "$job" "$pattern" | base64)
shell=() env=() run=
{
  IFS= read -r -d '' step_dir
  IFS= read -r -d '' step_shell
  while IFS= read -r -d '' pair && [[ -n $pair ]]; do env+=("$pair"); done
  run=$(cat)
} < <(base64 -d <<<"$parts")
case $step_shell in
  bash) shell=(bash --noprofile --norc -eo pipefail -c) ;;
  '') shell=(bash -e -c) ;;
  *) printf 'shell %s is not one runstep.sh runs\n' "$step_shell" >&2; exit 64 ;;
esac
cd "$checkout/$step_dir"
exec env ${env[@]+"${env[@]}"} "${shell[@]}" "$run"
