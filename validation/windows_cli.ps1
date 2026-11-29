param([Parameter(Mandatory=$true)][string]$Executable)
$ErrorActionPreference = 'Stop'
$env:SCOPER_TEST_EXE = (Resolve-Path $Executable).Path
$env:SCOPER_TEST_ROOT = Join-Path $env:RUNNER_TEMP 'Scoper & shell fixture'
$env:SCOPER_STATE_DIR = Join-Path $env:RUNNER_TEMP 'Scoper shell state'
New-Item -ItemType Directory -Path $env:SCOPER_TEST_ROOT -Force | Out-Null
Set-Content -LiteralPath (Join-Path $env:SCOPER_TEST_ROOT 'a & b.txt') -Value 'match $literal & text' -Encoding utf8NoBOM
$reply = & $env:SCOPER_TEST_EXE --project-root $env:SCOPER_TEST_ROOT grep -F -e '$literal & text' --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or $reply.result.count -ne 1) { throw 'PowerShell grep operands failed' }
$reply = & cmd.exe /d /c (Join-Path $PSScriptRoot 'windows_cli.cmd') | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or $reply.result.count -ne 1) { throw 'cmd.exe grep operands failed' }
