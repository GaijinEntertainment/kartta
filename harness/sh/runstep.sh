#!/usr/bin/env bash
# usage: harness gates ci-step <workflow.yml> <job> <step-name-regex|#N|--all> <checkout>
# Runs one `run` step of a GitHub workflow in <checkout>, in the step's working directory, under the shell flags the
# runner gives it, with the workflow's, the job's and the step's `env`, the nearer one winning, and exits with the
# step's status. The step is the one `run` step whose name matches the regex, or the job's Nth step as the file lists
# it, counted from 1, which selects a step that has no name. `--all` runs each `run` step of the job in order, one
# `== #N` line before each, and stops at the first that fails, with its status; it skips each `uses` step and each step
# with an `if`, which only the runner can evaluate, with one `== skip` line each, and ends with `== done ran=N
# skipped=N`, which adds `unreached=N`, the steps after a failed one. A step's `$GITHUB_PATH` lines go before PATH for
# the steps after it, the newest first, and its `$GITHUB_ENV` lines, `KEY=VALUE` alone, into their environment, below
# each step's own `env`; `$GITHUB_OUTPUT` is written and never read. The step's `working-directory` and `shell` fall
# back to the job's `defaults.run`, then the workflow's. `shell: bash` runs as `bash --noprofile --norc -eo pipefail`,
# and a step that names no shell as `bash -e`, without pipefail. A step whose text or env holds a `${{ }}` expression is
# refused, by `--all` before any step runs, since only the runner can expand it. A selection that names no single `run`
# step lists the job's steps with their numbers. Steps write into <checkout> as they do on the runner, `notices`'s
# generator among them, so give it a scratch worktree. Shows that a new CI check fails at a base and passes at a tip
# before the PR runs it.
set -euo pipefail
(( $# == 4 )) || { sed -n 2p "$0" >&2; exit 64; }
workflow=$1 job=$2 pattern=$3 checkout=$4
# With --all, prints one tab-separated line per step: `run` or `skip`, its number, and its label with the reason for a
# skip. Otherwise prints the step's directory and shell, then its env as NUL-separated KEY=VALUE pairs, then its run
# text, each part NUL-ended.
select='
  doc = YAML.load_file(ARGV[0])
  steps = doc.dig("jobs", ARGV[1], "steps") or abort "no job #{ARGV[1]}"
  label = lambda { |s|
    (s["name"] || (s["uses"] ? "uses: #{s["uses"]}" : s["run"].to_s.strip.lines.first.to_s.chomp)).to_s.tr("\t", " ")
  }
  listing = lambda { steps.each_with_index.map { |s, i| "  ##{i + 1} #{label.(s)}" }.join("\n") }
  parts = lambda { |step, n|
    env = [doc["env"], doc.dig("jobs", ARGV[1], "env"), step["env"]].compact.reduce({}, :merge)
      .map { |k, v| "#{k}=#{v}" }
    fallback = lambda { |key|
      step[key] || doc.dig("jobs", ARGV[1], "defaults", "run", key) || doc.dig("defaults", "run", key)
    }
    dir = fallback.("working-directory") || "."
    if ([step["run"], dir] + env).any? { |t| t.include?("${{") }
      abort "step ##{n} (#{label.(step)}) holds a ${{ }} expression"
    end
    [dir, fallback.("shell").to_s, *env].map { |t| t + "\0" }.join + "\0" + step["run"]
  }
  if ARGV[2] == "--all"
    lines = steps.each_with_index.map { |s, i|
      if !s["run"] then "skip\t#{i + 1}\t#{label.(s)}: runstep.sh runs no uses step"
      elsif s["if"] then "skip\t#{i + 1}\t#{label.(s)}: its if: #{s["if"]} needs the runner"
      else parts.(s, i + 1); "run\t#{i + 1}\t#{label.(s)}"
      end
    }
    puts lines
    exit
  end
  if ARGV[2] =~ /\A#(\d+)\z/
    n = $1.to_i
    step = steps[n - 1] if n >= 1
    abort "#{ARGV[1]} has no run step ##{n}; its steps:\n#{listing.()}" unless step && step["run"]
  else
    found = steps.each_with_index.select { |s, _| s["run"] && s["name"].to_s =~ Regexp.new(ARGV[2]) }
    unless found.size == 1
      abort "#{found.size} run steps of #{ARGV[1]} match #{ARGV[2]}, not one; its steps:\n#{listing.()}"
    end
    step, n = found[0][0], found[0][1] + 1
  end
  print parts.(step, n)
'
if [[ $pattern == --all ]]; then
  list=$(ruby -ryaml -e "$select" "$workflow" "$job" --all)
  files=$(mktemp -d)
  trap 'rm -rf "$files"' EXIT
  export GITHUB_ENV=$files/env GITHUB_PATH=$files/path GITHUB_OUTPUT=$files/output
  : >"$GITHUB_ENV" && : >"$GITHUB_PATH" && : >"$GITHUB_OUTPUT"
  ran=0 skipped=0
  while IFS=$'\t' read -r kind n text; do
    if [[ $kind == skip ]]; then
      printf '== skip #%s %s\n' "$n" "$text"
      skipped=$((skipped + 1))
      continue
    fi
    printf '== #%s %s\n' "$n" "$text"
    added=() path=$PATH
    while IFS= read -r line; do
      if [[ ! $line =~ ^[A-Za-z_][A-Za-z0-9_]*= ]]; then
        printf '$GITHUB_ENV holds %s, not KEY=VALUE\n' "$line" >&2
        exit 64
      fi
      if [[ $line == PATH=* ]]; then path=${line#PATH=}; else added+=("$line"); fi
    done <"$GITHUB_ENV"
    while IFS= read -r dir; do path=$dir:$path; done <"$GITHUB_PATH"
    status=0
    env ${added[@]+"${added[@]}"} PATH="$path" "$0" "$workflow" "$job" "#$n" "$checkout" </dev/null || status=$?
    ran=$((ran + 1))
    if (( status != 0 )); then
      printf '== #%s failed with %s\n== done ran=%s skipped=%s unreached=%s\n' "$n" "$status" "$ran" "$skipped" \
        "$(( $(wc -l <<<"$list") - n ))"
      exit "$status"
    fi
  done <<<"$list"
  printf '== done ran=%s skipped=%s\n' "$ran" "$skipped"
  exit 0
fi
parts=$(ruby -ryaml -e "$select" "$workflow" "$job" "$pattern" | base64)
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
