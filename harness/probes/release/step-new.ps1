$ErrorActionPreference = 'stop'
node -e "fs.appendFileSync(process.env.GITHUB_PATH, path.resolve('node_modules/.bin') + '\n')"
if ((Test-Path -LiteralPath variable:\LASTEXITCODE)) { exit $LASTEXITCODE }
