<#
.SYNOPSIS
  Modular ATP Core binary installer & legacy poisoned ui-profiles cleaner.
  Strictly zero Harness/MCP side effects: never runs --install-plugins and never touches host AI client configs.
#>
[CmdletBinding()]
param(
  [string]$SourceExe = '',
  [string]$OfflineBundleDir = '',
  [string]$ExpectedSha256 = '',
  [string]$InstallDir = '',
  [string[]]$UiProfilesDirs = @(),
  [string]$ShortcutDir = '',
  [switch]$CreateShortcut,
  [switch]$CleanUiProfiles,
  [switch]$SkipProcessStop,
  [switch]$SkipLaunch
)

. (Join-Path $PSScriptRoot 'common.ps1')

function Resolve-AtpSourceBinary {
  param(
    [string]$ExplicitExe,
    [string]$OfflineDir
  )
  if (-not [string]::IsNullOrWhiteSpace($ExplicitExe)) {
    if (Test-Path -LiteralPath $ExplicitExe -PathType Leaf) {
      return (Resolve-Path -LiteralPath $ExplicitExe).Path
    }
    throw "Specified -SourceExe does not exist: $ExplicitExe"
  }

  if (-not [string]::IsNullOrWhiteSpace($OfflineDir)) {
    $offlineCandidates = @(
      (Join-Path $OfflineDir 'atp-core\anything-to-prompt.exe'),
      (Join-Path $OfflineDir 'anything-to-prompt.exe')
    )
    foreach ($cand in $offlineCandidates) {
      if (Test-Path -LiteralPath $cand -PathType Leaf) {
        return (Resolve-Path -LiteralPath $cand).Path
      }
    }
  }

  $repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
  $localCandidates = @(
    (Join-Path $repoRoot 'apps\desktop\src-tauri\target\release\anything-to-prompt.exe'),
    (Join-Path $repoRoot 'release\anything-to-prompt.exe')
  )
  foreach ($cand in $localCandidates) {
    if (Test-Path -LiteralPath $cand -PathType Leaf) {
      return (Resolve-Path -LiteralPath $cand).Path
    }
  }

  throw 'anything-to-prompt.exe not found. Pass -SourceExe <path> or -OfflineBundleDir <dir>.'
}

$resolvedSrc = Resolve-AtpSourceBinary -ExplicitExe $SourceExe -OfflineDir $OfflineBundleDir
$verifiedSha = Assert-AtpFileSha256 -Path $resolvedSrc -ExpectedSha256 $ExpectedSha256

$binDir = Resolve-AtpBinDir -ExplicitDir $InstallDir
New-Item -ItemType Directory -Force -Path $binDir | Out-Null
$destExe = Join-Path $binDir 'anything-to-prompt.exe'

Get-ChildItem -LiteralPath $binDir -Filter 'anything-to-prompt.exe.old.*' -ErrorAction SilentlyContinue | ForEach-Object {
  Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue
}

if (-not $SkipProcessStop) {
  $running = @(Get-Process -Name 'anything-to-prompt' -ErrorAction SilentlyContinue)
  if ($running.Count -gt 0) {
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300
  }
}

$samePath = (Test-Path -LiteralPath $destExe -PathType Leaf) -and ((Resolve-Path -LiteralPath $destExe).Path -ieq $resolvedSrc)
if (-not $samePath) {
  $copied = $false
  for ($attempt = 1; $attempt -le 5; $attempt++) {
    try {
      Copy-Item -LiteralPath $resolvedSrc -Destination $destExe -Force
      $copied = $true
      break
    } catch {
      if ($attempt -eq 5) { throw }
      Start-Sleep -Milliseconds 200
    }
  }
  if (-not $copied -or -not (Test-Path -LiteralPath $destExe -PathType Leaf)) {
    throw "Failed to copy ATP binary to $destExe"
  }
}

$cleanupReport = $null
if ($CleanUiProfiles -or ($UiProfilesDirs -and $UiProfilesDirs.Count -gt 0)) {
  $cleanupReport = Clear-AtpPoisonedUiProfiles -UiProfilesDirs $UiProfilesDirs
}

$shortcutPath = $null
if ($CreateShortcut) {
  $targetShortcutDir = if (-not [string]::IsNullOrWhiteSpace($ShortcutDir)) {
    $ShortcutDir.Trim()
  } else {
    [Environment]::GetFolderPath('Desktop')
  }
  if (-not [string]::IsNullOrWhiteSpace($targetShortcutDir)) {
    New-Item -ItemType Directory -Force -Path $targetShortcutDir | Out-Null
    $shortcutPath = Join-Path $targetShortcutDir 'Anything-to-Prompt.url'
    $urlTarget = $destExe.Replace('\', '/')
    $shortcutContent = "[InternetShortcut]`r`nURL=file:///$urlTarget`r`nIconIndex=0`r`nIconFile=$destExe`r`n"
    Write-AtpUtf8NoBom -Path $shortcutPath -Content $shortcutContent
  }
}

if (-not $SkipLaunch) {
  Start-Process -FilePath $destExe -ArgumentList @('--ensure-running', '--launched-by', 'setup-wizard')
}

[pscustomobject]@{
  installedExe  = $destExe
  sha256        = $verifiedSha
  shortcutPath  = $shortcutPath
  uiProfiles    = $cleanupReport
} | ConvertTo-Json -Depth 5
