<#
.SYNOPSIS
  Shared helper library for Anything-to-Prompt Setup Wizard modular PowerShell scripts.
  Strictly UTF-8 without BOM and strictly zero writes to any host AI client profile.
#>
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Write-AtpUtf8NoBom {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][AllowEmptyString()][string]$Content
  )
  $parent = Split-Path -Parent $Path
  if ($parent -and -not (Test-Path -LiteralPath $parent)) {
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
  }
  $utf8NoBom = [System.Text.UTF8Encoding]::new($false)
  [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Test-AtpCommandExists {
  param([Parameter(Mandatory = $true)][string]$Name)
  return ($null -ne (Get-Command -Name $Name -ErrorAction SilentlyContinue))
}

function Resolve-AtpBinDir {
  param([string]$ExplicitDir = '')
  if (-not [string]::IsNullOrWhiteSpace($ExplicitDir)) {
    return $ExplicitDir.Trim()
  }
  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw 'LOCALAPPDATA is not set. Pass -InstallDir <path> explicitly.'
  }
  return (Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\bin')
}

function Resolve-AtpMcpDepsDir {
  param([string]$ExplicitDir = '')
  if (-not [string]::IsNullOrWhiteSpace($ExplicitDir)) {
    return $ExplicitDir.Trim()
  }
  if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw 'LOCALAPPDATA is not set. Pass -InstallDir <path> explicitly.'
  }
  return (Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\mcp-deps')
}

function Resolve-AtpUiProfilesDirs {
  param([string[]]$ExplicitDirs = @())
  if ($ExplicitDirs -and $ExplicitDirs.Count -gt 0) {
    return @($ExplicitDirs | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  }
  $dirs = New-Object System.Collections.Generic.List[string]
  if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    $dirs.Add((Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\ui-profiles'))
    $dirs.Add((Join-Path $env:LOCALAPPDATA 'io.anythingtoprompt.desktop\ui-profiles'))
  }
  if (-not [string]::IsNullOrWhiteSpace($env:APPDATA)) {
    $dirs.Add((Join-Path $env:APPDATA 'AnythingToPrompt\ui-profiles'))
    $dirs.Add((Join-Path $env:APPDATA 'io.anythingtoprompt.desktop\ui-profiles'))
  }
  return $dirs.ToArray()
}

function Assert-AtpFileSha256 {
  param(
    [Parameter(Mandatory = $true)][string]$Path,
    [string]$ExpectedSha256 = ''
  )
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw "Artifact file not found for SHA256 verification: $Path"
  }

  $expected = $ExpectedSha256
  if ([string]::IsNullOrWhiteSpace($expected)) {
    $sidecar = "$Path.sha256"
    if (Test-Path -LiteralPath $sidecar -PathType Leaf) {
      $rawSidecar = Get-Content -LiteralPath $sidecar -Raw -Encoding UTF8
      if ($rawSidecar) {
        $tokens = $rawSidecar.Trim() -split '\s+'
        if ($tokens.Count -gt 0) {
          $expected = $tokens[0]
        }
      }
    }
  }

  if ([string]::IsNullOrWhiteSpace($expected)) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
  }

  $normalized = $expected.Trim()
  if ($normalized.StartsWith('sha256:', [System.StringComparison]::OrdinalIgnoreCase)) {
    $normalized = $normalized.Substring(7).Trim()
  }
  $normalized = $normalized.ToLowerInvariant()
  if ($normalized.Length -ne 64 -or ($normalized -notmatch '^[0-9a-f]{64}$')) {
    throw "Malformed expected SHA256 digest: '$ExpectedSha256'"
  }

  $actual = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $normalized) {
    throw "SHA256 verification failed for '$Path': expected=$normalized, actual=$actual"
  }
  return $actual
}

function Invoke-AtpCheckedCommand {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [string[]]$ArgumentList = @(),
    [Parameter(Mandatory = $true)][string]$Context
  )
  & $FilePath @ArgumentList
  if ($LASTEXITCODE -ne 0) {
    throw "$Context failed (exit=$LASTEXITCODE): $FilePath $($ArgumentList -join ' ')"
  }
}

function Invoke-AtpWithRetry {
  param(
    [Parameter(Mandatory = $true)][scriptblock]$Action,
    [Parameter(Mandatory = $true)][string]$Context,
    [int]$MaxRetries = 2,
    [int]$BackoffMs = 400
  )
  $total = [Math]::Max(1, $MaxRetries + 1)
  $lastError = $null
  for ($attempt = 1; $attempt -le $total; $attempt++) {
    try {
      return (& $Action)
    } catch {
      $lastError = $_
      if ($attempt -lt $total) {
        Write-Warning "[$Context] Attempt $attempt/$total failed: $($_.Exception.Message). Retrying..."
        if ($BackoffMs -gt 0) {
          Start-Sleep -Milliseconds $BackoffMs
        }
      }
    }
  }
  throw "$Context failed after $total attempts: $($lastError.Exception.Message)"
}

function Clear-AtpPoisonedUiProfiles {
  param([string[]]$UiProfilesDirs = @())
  $targetDirs = Resolve-AtpUiProfilesDirs -ExplicitDirs $UiProfilesDirs
  $scanned = 0
  $removed = New-Object System.Collections.Generic.List[string]

  foreach ($dir in $targetDirs) {
    if (-not $dir -or -not (Test-Path -LiteralPath $dir -PathType Container)) {
      continue
    }
    $files = @(Get-ChildItem -LiteralPath $dir -Filter '*.json' -File -ErrorAction SilentlyContinue)
    foreach ($file in $files) {
      $scanned++
      $poisoned = $false
      try {
        $raw = Get-Content -LiteralPath $file.FullName -Raw -Encoding UTF8
        $obj = $raw | ConvertFrom-Json -ErrorAction Stop
        if ($null -eq $obj) {
          $poisoned = $true
        } else {
          foreach ($prop in @('auto_wake_omniparser', 'autoWakeOmniparser', 'force_omniparser', 'scheme_b_auto_wake')) {
            if ($obj.PSObject.Properties[$prop] -and $obj.$prop -eq $true) {
              $poisoned = $true
              break
            }
          }
        }
      } catch {
        $poisoned = $true
      }

      if ($poisoned) {
        Remove-Item -LiteralPath $file.FullName -Force -ErrorAction Stop
        $removed.Add($file.FullName)
      }
    }
  }

  return [pscustomobject]@{
    scannedFiles = $scanned
    removedFiles = $removed.ToArray()
  }
}

function Copy-AtpDirectoryVerified {
  param(
    [Parameter(Mandatory = $true)][string]$SourceDir,
    [Parameter(Mandatory = $true)][string]$DestDir
  )
  if (-not (Test-Path -LiteralPath $SourceDir -PathType Container)) {
    throw "Offline source directory does not exist: $SourceDir"
  }
  New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
  $items = @(Get-ChildItem -LiteralPath $SourceDir -Force)
  foreach ($item in $items) {
    if ($item.Name.EndsWith('.sha256', [System.StringComparison]::OrdinalIgnoreCase)) {
      continue
    }
    $dstPath = Join-Path $DestDir $item.Name
    if ($item.PSIsContainer) {
      Copy-AtpDirectoryVerified -SourceDir $item.FullName -DestDir $dstPath
    } else {
      $null = Assert-AtpFileSha256 -Path $item.FullName
      Copy-Item -LiteralPath $item.FullName -Destination $dstPath -Force
    }
  }
}
