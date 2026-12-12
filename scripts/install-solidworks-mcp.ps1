<#
.SYNOPSIS
  Anything-to-Prompt -- Zegel-SW v2 SolidWorks MCP Ecosystem Installer (MIT).
  Locates Zegel-SW v2 (or Zegel-SWE fallback), verifies a pywin32-capable Python interpreter,
  and when -ConfigureDsh is passed, stages a standalone DSH MCP plugin bundle under
  %LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\atp-solidworks-mcp without modifying
  ~/.dsh/profiles/web/ directly.

.EXAMPLE
  pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\install-solidworks-mcp.ps1 -RepoPath "C:\path\to\zegel-sw-v2" -ConfigureDsh
#>
[CmdletBinding()]
param(
  [string]$RepoPath = '',
  [string]$RepoUrl = '',
  [string]$InstallDir = $(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\mcp-deps\zegel-sw-v2' } else { '' }),
  [string]$PythonPath = '',
  [string]$DshBundleDir = '',
  [switch]$ConfigureDsh,
  [switch]$ForceUpdate,
  [switch]$ConfigureExternalClients
)

$ErrorActionPreference = 'Stop'

function Write-Utf8NoBom([string]$Path, [string]$Content) {
  $parent = Split-Path -Parent $Path
  if ($parent -and -not (Test-Path $parent)) {
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
  }
  $tmp = "$Path.tmp.$PID"
  [System.IO.File]::WriteAllText($tmp, $Content, [System.Text.UTF8Encoding]::new($false))
  Move-Item -Force -Path $tmp -Destination $Path
}

function Resolve-SolidWorksMcpRepo {
  param([string]$ExplicitRepo, [string]$DefaultInstall, [string]$CloneUrl = '')

  if (-not [string]::IsNullOrWhiteSpace($ExplicitRepo)) {
    if (Test-Path (Join-Path $ExplicitRepo 'mcp-server\server.py')) {
      return (Resolve-Path $ExplicitRepo).Path
    }
    throw "Specified -RepoPath is missing mcp-server\server.py: $ExplicitRepo"
  }

  $workspaceParent = if ($PSScriptRoot) { Split-Path -Parent (Split-Path -Parent $PSScriptRoot) } else { '' }
  $candidates = @(
    $env:SOLIDWORKS_MCP_REPO,
    $DefaultInstall,
    $(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\mcp-deps\zegel-swe' } else { '' }),
    $(if ($workspaceParent) { Join-Path $workspaceParent 'zegel-sw-v2' } else { '' }),
    $(if ($workspaceParent) { Join-Path $workspaceParent 'zegel-swe' } else { '' })
  )
  foreach ($c in $candidates) {
    if (-not [string]::IsNullOrWhiteSpace($c) -and (Test-Path (Join-Path $c 'mcp-server\server.py'))) {
      return (Resolve-Path $c).Path
    }
  }

  $resolvedUrl = if (-not [string]::IsNullOrWhiteSpace($CloneUrl)) { $CloneUrl.Trim() } else { [string]$env:SOLIDWORKS_MCP_REPO_URL }
  if ([string]::IsNullOrWhiteSpace($resolvedUrl)) {
    throw 'Local Zegel-SW v2 / Zegel-SWE repository not found. Pass -RepoPath, set SOLIDWORKS_MCP_REPO, or provide -RepoUrl / SOLIDWORKS_MCP_REPO_URL.'
  }
  if ([string]::IsNullOrWhiteSpace($DefaultInstall)) {
    throw 'LOCALAPPDATA is not set. Pass -InstallDir or -RepoPath explicitly.'
  }
  if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    throw 'git is not installed and no local Zegel-SW repository was found. Pass -RepoPath to point to a local checkout.'
  }
  $parent = Split-Path $DefaultInstall -Parent
  if ($parent -and -not (Test-Path $parent)) { New-Item -ItemType Directory -Path $parent -Force | Out-Null }
  Write-Host "[Anything-to-Prompt] Cloning SolidWorks MCP repo -> $DefaultInstall" -ForegroundColor Cyan
  git clone --depth 1 $resolvedUrl $DefaultInstall
  if ($LASTEXITCODE -ne 0) { throw "git clone failed (exit=$LASTEXITCODE)." }
  return (Resolve-Path $DefaultInstall).Path
}

function Test-PythonHasPyWin32 {
  param([string]$ExePath)
  if (-not $ExePath -or -not (Test-Path $ExePath)) { return $false }
  try {
    $null = & $ExePath -c 'import win32com.client' 2>$null
    return ($LASTEXITCODE -eq 0)
  } catch {
    return $false
  }
}

function Resolve-VerifiedPythonPath {
  param([string]$ExplicitPy, [string]$RepoRoot)

  $candidates = New-Object System.Collections.Generic.List[string]
  if ($ExplicitPy) { $candidates.Add($ExplicitPy) }

  foreach ($rel in @('.venv\Scripts\python.exe', 'venv\Scripts\python.exe', 'mcp-server\.venv\Scripts\python.exe')) {
    $p = Join-Path $RepoRoot $rel
    if (Test-Path $p) { $candidates.Add((Resolve-Path $p).Path) }
  }

  if ($env:VIRTUAL_ENV) {
    $p = Join-Path $env:VIRTUAL_ENV 'Scripts\python.exe'
    if (Test-Path $p) { $candidates.Add((Resolve-Path $p).Path) }
  }
  if ($env:CONDA_PREFIX) {
    $p = Join-Path $env:CONDA_PREFIX 'python.exe'
    if (Test-Path $p) { $candidates.Add((Resolve-Path $p).Path) }
  }

  if (Get-Command py -ErrorAction SilentlyContinue) {
    try {
      $pyExe = (& py -3 -c 'import sys; print(sys.executable)' 2>$null | Select-Object -First 1)
      if ($pyExe -and (Test-Path $pyExe.Trim())) { $candidates.Add($pyExe.Trim()) }
    } catch {}
  }
  foreach ($cmd in (Get-Command python -All -ErrorAction SilentlyContinue)) {
    if ($cmd.Source -and (Test-Path $cmd.Source)) { $candidates.Add($cmd.Source) }
  }

  $seen = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($cand in $candidates) {
    if (-not $seen.Add($cand)) { continue }
    if (Test-PythonHasPyWin32 -ExePath $cand) {
      return (Resolve-Path $cand).Path
    }
  }

  throw 'No Python interpreter with pywin32 found. Run `pip install pywin32` or pass -PythonPath <path-to-python.exe>.'
}

function Upsert-DshSolidWorksPatch {
  param(
    [string]$PatchFile,
    [string]$PythonExe,
    [string]$ServerScript,
    [string]$RepoRoot,
    [bool]$ReplaceExisting
  )

  $escapedPyExe = $PythonExe.Replace("'", "''")
  $escapedServer = $ServerScript.Replace("'", "''")
  $escapedCwd = $RepoRoot.Replace("'", "''")
  $block = @"
# Anything-to-Prompt <-> Zegel-SW v2 SolidWorks MCP (sw-target/v2)
- insert:
    - id: mcp-solidworks
      name: "@deepseek-ai/dsh-mcp-client"
      config:
        transport: stdio
        serverName: solidworks
        command: '$escapedPyExe'
        args:
          - '$escapedServer'
        cwd: '$escapedCwd'
        toolCallTimeoutMs: 180000
        failOnStartupError: false
"@

  $raw = ''
  if (Test-Path $PatchFile) {
    $raw = Get-Content $PatchFile -Raw -Encoding UTF8
    if ($null -eq $raw) { $raw = '' }
  }

  if ($raw -match '(?m)^\s*-\s*id:\s*mcp-solidworks\b') {
    if (-not $ReplaceExisting) {
      Write-Host "[Anything-to-Prompt] $PatchFile already contains mcp-solidworks (kept existing). Pass -ForceUpdate to overwrite." -ForegroundColor Yellow
      return
    }
    $pattern = '(?ms)(?:^#\s*Anything-to-Prompt[^\r\n]*\r?\n)?^-\s*insert:\s*\r?\n\s*-\s*id:\s*mcp-solidworks\b.*?(?=^(?:-\s*insert:|#\s*[^\r\n]+\r?\n-\s*insert:)|\z)'
    $updated = [System.Text.RegularExpressions.Regex]::Replace($raw, $pattern, ($block.TrimEnd() + "`n`n"))
    Write-Utf8NoBom $PatchFile $updated
    Write-Host "[Anything-to-Prompt] Updated mcp-solidworks block in $PatchFile." -ForegroundColor Green
  } else {
    $prefix = if ($raw.Length -gt 0 -and -not $raw.EndsWith("`n")) { "`n`n" } elseif ($raw.Length -gt 0) { "`n" } else { '' }
    Write-Utf8NoBom $PatchFile ($raw + $prefix + $block.TrimEnd() + "`n")
    Write-Host "[Anything-to-Prompt] Added mcp-solidworks block to $PatchFile." -ForegroundColor Green
  }
}

function Stage-DshSolidWorksBundle {
  param(
    [string]$BundleDir,
    [string]$PythonExe,
    [string]$ServerScript,
    [string]$RepoRoot,
    [bool]$ReplaceExisting
  )

  if ([string]::IsNullOrWhiteSpace($BundleDir)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
      throw 'LOCALAPPDATA is not set. Pass -DshBundleDir <path> explicitly.'
    }
    $BundleDir = Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\dsh-bundles\atp-solidworks-mcp'
  }

  New-Item -ItemType Directory -Force -Path $BundleDir | Out-Null

  $pkg = @{
    name        = '@local/atp-solidworks-mcp'
    version     = '1.0.0'
    private     = $true
    license     = 'MIT'
    description = 'Anything-to-Prompt Zegel-SW v2 SolidWorks MCP Bundle'
    dsh         = @{
      bundle = @{
        patch = './cordis.patch.yml'
      }
    }
    engines     = @{
      dsh = '>=0.2.3-alpha.3'
    }
  } | ConvertTo-Json -Depth 5
  Write-Utf8NoBom (Join-Path $BundleDir 'package.json') ($pkg + "`n")

  $patchPath = Join-Path $BundleDir 'cordis.patch.yml'
  Upsert-DshSolidWorksPatch `
    -PatchFile $patchPath `
    -PythonExe $PythonExe `
    -ServerScript $ServerScript `
    -RepoRoot $RepoRoot `
    -ReplaceExisting $ReplaceExisting
  return $BundleDir
}

$swRepo = Resolve-SolidWorksMcpRepo -ExplicitRepo $RepoPath -DefaultInstall $InstallDir -CloneUrl $RepoUrl
$serverPy = Join-Path $swRepo 'mcp-server\server.py'
if (-not (Test-Path $serverPy)) {
  throw "SolidWorks MCP server script not found: $serverPy"
}
$verifiedPython = Resolve-VerifiedPythonPath -ExplicitPy $PythonPath -RepoRoot $swRepo

Write-Host "[Anything-to-Prompt] SolidWorks Repo : $swRepo" -ForegroundColor Green
Write-Host "[Anything-to-Prompt] MCP Server      : $serverPy" -ForegroundColor Green
Write-Host "[Anything-to-Prompt] Verified Python : $verifiedPython (pywin32 OK)" -ForegroundColor Green

if ($ConfigureDsh) {
  $stagedDir = Stage-DshSolidWorksBundle `
    -BundleDir $DshBundleDir `
    -PythonExe $verifiedPython `
    -ServerScript $serverPy `
    -RepoRoot $swRepo `
    -ReplaceExisting ([bool]$ForceUpdate)
  Write-Host "[DSH] Staged standalone SolidWorks MCP bundle -> $stagedDir" -ForegroundColor Green
  Write-Host "[DSH] Install via DSH Plugins Manager (install_bundle) pointing to: $stagedDir" -ForegroundColor Cyan
}

if ($ConfigureExternalClients) {
  $regScript = Join-Path $swRepo 'mcp-server\register_all_ai_mcp.ps1'
  if (Test-Path $regScript) {
    Write-Host "[Anything-to-Prompt] Running multi-client registration script ($regScript)..." -ForegroundColor Cyan
    $shellExe = if (Get-Command pwsh -ErrorAction SilentlyContinue) { 'pwsh' } else { 'powershell' }
    & $shellExe -NoProfile -ExecutionPolicy Bypass -File $regScript
    if ($LASTEXITCODE -ne 0) {
      throw "Multi-client registration script failed (exit=$LASTEXITCODE): $regScript"
    }
  }
}

Write-Host '[Anything-to-Prompt] SolidWorks sw-target/v2 ecosystem setup complete.' -ForegroundColor Cyan
