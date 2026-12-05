<#
.SYNOPSIS
  Install Anything-to-Prompt as a shared companion dependency binary and register plugins for
  DeepSeek Harness (DSH), Antigravity, Claude Code, and Codex, then launch quietly.
#>
param(
  [string]$SourceExe = "",
  [string]$InstallDir = "",
  [switch]$SkipProcessStop,
  [switch]$SkipLaunch
)

$ErrorActionPreference = 'Stop'

function Resolve-CompanionInstallDir([string]$ExplicitDir) {
  if (-not [string]::IsNullOrWhiteSpace($ExplicitDir)) {
    return $ExplicitDir.Trim()
  }
  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw "LOCALAPPDATA is not set. Pass -InstallDir <path> explicitly."
  }
  return (Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\bin')
}

function Copy-CompanionBinary([string]$SourcePath, [string]$DestPath) {
  $destDir = Split-Path -Parent $DestPath
  New-Item -ItemType Directory -Force -Path $destDir | Out-Null

  # Clean up stale .old.* leftovers from previous atomic swaps when unlocked
  Get-ChildItem -Path $destDir -Filter 'anything-to-prompt.exe.old.*' -ErrorAction SilentlyContinue | ForEach-Object {
    Remove-Item -Force $_.FullName -ErrorAction SilentlyContinue
  }

  $srcFull = (Resolve-Path $SourcePath).Path
  if ((Test-Path $DestPath) -and ((Resolve-Path $DestPath).Path -ieq $srcFull)) {
    return
  }

  $copied = $false
  for ($attempt = 1; $attempt -le 5; $attempt++) {
    try {
      Copy-Item -Force $srcFull $DestPath
      $copied = $true
      break
    } catch {
      if ($attempt -eq 5) { throw }
      Start-Sleep -Milliseconds 200
    }
  }
  if (-not $copied -or -not (Test-Path $DestPath)) {
    throw "Failed to install companion binary to $DestPath"
  }
}

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = Split-Path -Parent $scriptDir

if (-not $SourceExe) {
  $candidates = @(
    (Join-Path $repoRoot 'apps\desktop\src-tauri\target\release\anything-to-prompt.exe'),
    (Join-Path $repoRoot 'release\anything-to-prompt.exe')
  )
  foreach ($c in $candidates) {
    if (Test-Path $c) { $SourceExe = $c; break }
  }
}

if (-not $SourceExe -or -not (Test-Path $SourceExe)) {
  throw "anything-to-prompt.exe not found. Pass -SourceExe <path> or build first."
}

$binDir = Resolve-CompanionInstallDir $InstallDir
$destExe = Join-Path $binDir 'anything-to-prompt.exe'

if (-not $SkipProcessStop) {
  $running = @(Get-Process anything-to-prompt -ErrorAction SilentlyContinue)
  if ($running.Count -gt 0) {
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300
  }
}

Copy-CompanionBinary -SourcePath $SourceExe -DestPath $destExe

Write-Host "[Anything-to-Prompt] Installed runtime dependency -> $destExe"
Write-Host "[Anything-to-Prompt] Registering plugins for DSH / Antigravity / Claude Code / Codex..."
$regProc = Start-Process -FilePath $destExe -ArgumentList @('--install-plugins') -Wait -NoNewWindow -PassThru
if ($regProc.ExitCode -ne 0) {
  throw "Plugin registration (--install-plugins) failed with exit code $($regProc.ExitCode)."
}

if (-not $SkipLaunch) {
  Write-Host "[Anything-to-Prompt] Requesting background companion start (--ensure-running; skipped automatically if explicit_user_quit is enabled)..."
  Start-Process -FilePath $destExe -ArgumentList @('--ensure-running', '--launched-by', 'installer')
}
