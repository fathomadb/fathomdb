param([Parameter(Mandatory = $true)][string]$Version)
$ErrorActionPreference = 'Stop'
if ($Version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$') {
  throw "smoke-npm-package: invalid version '$Version'"
}
$PSNativeCommandUseErrorActionPreference = $false
$consumer = Join-Path $PSScriptRoot 'registry-node.mjs'
$work = Join-Path ([System.IO.Path]::GetTempPath()) ("fathomdb-npm-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
try {
  Push-Location $work
  npm init -y | Out-Null
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
  if ($env:FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS) {
    if ($env:FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS -cnotmatch '^[1-9][0-9]*$') {
      throw "smoke-npm-package: FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS must be an integer >= 1 (got '$($env:FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS)')"
    }
    $maxAttempts = [int]$env:FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS
  } else {
    $maxAttempts = 12
  }
  if ($env:FATHOMDB_SMOKE_NPM_RETRY_DELAY_SECS) {
    if ($env:FATHOMDB_SMOKE_NPM_RETRY_DELAY_SECS -cnotmatch '^[0-9]+$') {
      throw "smoke-npm-package: FATHOMDB_SMOKE_NPM_RETRY_DELAY_SECS must be an integer >= 0 (got '$($env:FATHOMDB_SMOKE_NPM_RETRY_DELAY_SECS)')"
    }
    $retryDelay = [int]$env:FATHOMDB_SMOKE_NPM_RETRY_DELAY_SECS
  } else {
    $retryDelay = 15
  }
  $installLog = Join-Path $work 'npm-install.log'
  $installExit = 0
  for ($attempt = 1; $attempt -le $maxAttempts; $attempt++) {
    npm install --loglevel=warn "fathomdb@$Version" *> $installLog
    $installExit = $LASTEXITCODE
    if ($installExit -eq 0) { break }
    $logText = if (Test-Path $installLog) { Get-Content -Raw $installLog } else { '' }
    $isSkew = $logText -match 'ETARGET|E404|No matching version found for'
    if ($attempt -lt $maxAttempts -and $isSkew) {
      Write-Error "smoke-npm-package: transient npm registry skew on attempt $attempt/$maxAttempts; retrying in ${retryDelay}s" -ErrorAction Continue
      if ($retryDelay -gt 0) { Start-Sleep -Seconds $retryDelay }
      continue
    }
    break
  }
  node $consumer inspect $work $Version $installLog $installExit | Out-Null
  $checkExit = $LASTEXITCODE
  if ($installExit -ne 0) { exit $installExit }
  if ($checkExit -ne 0) { exit $checkExit }
  node $consumer write $work $Version
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
  node $consumer reopen $work $Version
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally {
  Pop-Location
  Remove-Item -Recurse -Force $work
}
