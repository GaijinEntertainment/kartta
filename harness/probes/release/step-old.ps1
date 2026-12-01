$ErrorActionPreference = 'stop'
echo "$PWD/node_modules/.bin" >> "$GITHUB_PATH"
if ((Test-Path -LiteralPath variable:\LASTEXITCODE)) { exit $LASTEXITCODE }
