$ErrorActionPreference = 'Stop'
node (Join-Path $PSScriptRoot 'make-logo.mjs') @args
exit $LASTEXITCODE
