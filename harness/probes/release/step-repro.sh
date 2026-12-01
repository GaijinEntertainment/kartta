#!/bin/sh
# Usage, inside node:24.22.0-trixie-slim with the scratch mounted at /s: sh /s/step-repro.sh
# Runs the CI step on main and its replacement under pwsh, as the runner wraps a `run:`, each with an empty GITHUB_PATH.
export DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1 DOTNET_CLI_TELEMETRY_OPTOUT=1 POWERSHELL_TELEMETRY_OPTOUT=1
cp -r /s/pwsh-dl/pwsh /tmp/pwsh
chmod +x /tmp/pwsh/pwsh
mkdir -p /tmp/w && cd /tmp/w
for step in old new; do
	export GITHUB_PATH=/tmp/github_path_$step
	: > "$GITHUB_PATH"
	/tmp/pwsh/pwsh -command ". '/s/step-$step.ps1'"
	echo "step-$step exit=$? GITHUB_PATH holds: [$(cat "$GITHUB_PATH")]"
done
