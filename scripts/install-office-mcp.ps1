<#
.SYNOPSIS
  Anything-to-Prompt -- Official Office / WPS Live-Edit MCP Ecosystem Installer (All MIT).
  Installs open-source MCP servers so AI agents can edit already-open documents in place
  without closing them or overwriting locked files on disk.

.DESCRIPTION
  Supported Suites:
    - WPS Office (WPS 12):
        * wps-office -> lc2panda/wps-skills (MIT)
    - Microsoft Office 2016-2026 / 365:
        * excel-live -> @negokaz/excel-mcp-server (MIT, native Go COM)
        * word-live  -> ykarapazar/word-mcp-live (MIT, Python pywin32)
        * ppt-live   -> ykuwai/ppt-mcp (MIT, Python pywin32)

  When -ConfigureDsh is set, stages a standalone DSH MCP plugin bundle under
  %LOCALAPPDATA%\AnythingToPrompt\dsh-bundles\atp-office-mcp without modifying
  ~/.dsh/profiles/web/ directly.

.EXAMPLE
  pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\install-office-mcp.ps1 -Suite all -ConfigureDsh
#>
[CmdletBinding()]
param(
  [ValidateSet('auto', 'wps', 'msoffice', 'all')]
  [string]$Suite = 'auto',

  [string]$InstallDir = $(if ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\mcp-deps' } else { '' }),

  [string]$DshBundleDir = '',

  [switch]$ConfigureDsh,
  [switch]$SkipSkills
)

$ErrorActionPreference = 'Stop'

function Test-CommandExists([string]$Name) {
  return $null -ne (Get-Command $Name -ErrorAction SilentlyContinue)
}

function Resolve-DshHome {
  if (-not [string]::IsNullOrWhiteSpace($env:DSH_HOME)) {
    return $env:DSH_HOME.Trim()
  }
  return (Join-Path $env:USERPROFILE '.dsh')
}

function Write-Utf8NoBom([string]$Path, [string]$Content) {
  $parent = Split-Path -Parent $Path
  if ($parent -and -not (Test-Path $parent)) {
    New-Item -ItemType Directory -Force -Path $parent | Out-Null
  }
  $tmp = "$Path.tmp.$PID"
  [System.IO.File]::WriteAllText($tmp, $Content, [System.Text.UTF8Encoding]::new($false))
  Move-Item -Force -Path $tmp -Destination $Path
}

function Invoke-CheckedCommand([string]$FilePath, [string[]]$ArgumentList, [string]$Context) {
  & $FilePath @ArgumentList
  if ($LASTEXITCODE -ne 0) {
    throw "$Context failed (exit=$LASTEXITCODE): $FilePath $($ArgumentList -join ' ')"
  }
}

function Detect-InstalledSuites {
  $hasWps = $false
  $hasMso = $false

  if (Get-Process wps,et,wpp -ErrorAction SilentlyContinue) { $hasWps = $true }
  if (-not $hasWps) {
    foreach ($prog in @('KWPS.Application', 'KET.Application', 'KWPP.Application')) {
      if (Test-Path "Registry::HKEY_CLASSES_ROOT\$prog") { $hasWps = $true; break }
    }
  }

  foreach ($exe in @('WINWORD.EXE', 'excel.exe', 'powerpnt.exe')) {
    foreach ($root in @('HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths', 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths')) {
      if (Test-Path "$root\$exe") { $hasMso = $true; break }
    }
    if ($hasMso) { break }
  }

  return [pscustomobject]@{ Wps = $hasWps; MsOffice = $hasMso }
}

function Stage-DshOfficeBundle {
  param(
    [string]$BundleDir,
    [object[]]$Servers
  )

  if ([string]::IsNullOrWhiteSpace($BundleDir)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
      throw 'LOCALAPPDATA is not set. Pass -DshBundleDir <path> explicitly.'
    }
    $BundleDir = Join-Path $env:LOCALAPPDATA 'AnythingToPrompt\dsh-bundles\atp-office-mcp'
  }

  New-Item -ItemType Directory -Force -Path $BundleDir | Out-Null

  $pkg = @{
    name        = '@local/atp-office-mcp'
    version     = '1.0.0'
    private     = $true
    license     = 'MIT'
    description = 'Anything-to-Prompt Office/WPS Live-Edit MCP Bundle'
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

  $sections = New-Object System.Collections.Generic.List[string]
  foreach ($srv in $Servers) {
    $argsYaml = ''
    if ($srv.Args -and $srv.Args.Count -gt 0) {
      $argsLines = $srv.Args | ForEach-Object { "          - '$(([string]$_).Replace("'", "''"))'" }
      $argsYaml = "        args:`n" + ($argsLines -join "`n") + "`n"
    } else {
      $argsYaml = "        args: []`n"
    }
    $cmdEsc = ([string]$srv.Command).Replace("'", "''")
    $cwdEsc = ([string]$srv.Cwd).Replace("'", "''")
    $block = @"
# Anything-to-Prompt Office/WPS Live MCP ($($srv.Repo))
- insert:
    - id: $($srv.Id)
      name: "@deepseek-ai/dsh-mcp-client"
      config:
        transport: stdio
        serverName: $($srv.ServerName)
        command: '$cmdEsc'
$argsYaml        cwd: '$cwdEsc'
        toolCallTimeoutMs: 120000
        failOnStartupError: false
"@
    $sections.Add($block.TrimEnd())
  }

  $patchPath = Join-Path $BundleDir 'cordis.patch.yml'
  Write-Utf8NoBom $patchPath (($sections -join "`n`n") + "`n")
  return $BundleDir
}

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
  throw 'LOCALAPPDATA is not set. Pass -InstallDir <path> explicitly.'
}

$wantWps = $false
$wantMso = $false
if ($Suite -eq 'auto') {
  $det = Detect-InstalledSuites
  $wantWps = $det.Wps
  $wantMso = $det.MsOffice
  Write-Host "[Auto-Detect] WPS Office=$wantWps | MS Office 2016-2026=$wantMso" -ForegroundColor Cyan
  if (-not $wantWps -and -not $wantMso) {
    Write-Host 'No Office/WPS installation auto-detected. Use -Suite wps, -Suite msoffice, or -Suite all.' -ForegroundColor Yellow
    exit 0
  }
} elseif ($Suite -eq 'wps') {
  $wantWps = $true
} elseif ($Suite -eq 'msoffice') {
  $wantMso = $true
} elseif ($Suite -eq 'all') {
  $wantWps = $true
  $wantMso = $true
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$installedServers = New-Object System.Collections.Generic.List[object]

# ==============================================================================
# 1. WPS Office -> lc2panda/wps-skills (MIT)
# ==============================================================================
if ($wantWps) {
  Write-Host "`n=== Installing WPS Live MCP: lc2panda/wps-skills (MIT) ===" -ForegroundColor Green
  if (-not (Test-CommandExists 'git')) { throw 'git is required to install lc2panda/wps-skills.' }
  if (-not (Test-CommandExists 'node') -or -not (Test-CommandExists 'npm')) { throw 'Node.js >= 18 and npm are required to build wps-skills.' }

  $wpsRepoDir = Join-Path $InstallDir 'wps-skills'
  if (Test-Path (Join-Path $wpsRepoDir '.git')) {
    Write-Host "Updating existing wps-skills repo at $wpsRepoDir..."
    Invoke-CheckedCommand 'git' @('-C', $wpsRepoDir, 'pull', '--ff-only') 'git pull wps-skills'
  } else {
    Write-Host "Cloning https://github.com/lc2panda/wps-skills.git -> $wpsRepoDir..."
    Invoke-CheckedCommand 'git' @('clone', '--depth', '1', 'https://github.com/lc2panda/wps-skills.git', $wpsRepoDir) 'git clone wps-skills'
  }

  $mcpDir = Join-Path $wpsRepoDir 'wps-office-mcp'
  Push-Location $mcpDir
  try {
    Invoke-CheckedCommand 'npm' @('install') "npm install in $mcpDir"
    Invoke-CheckedCommand 'npm' @('run', 'build') "npm run build in $mcpDir"
  } finally {
    Pop-Location
  }

  $entryJs = Join-Path $mcpDir 'dist\index.js'
  if (-not (Test-Path $entryJs)) { throw "Expected built MCP entry not found: $entryJs" }
  $nodeExe = (Get-Command node).Source

  $installedServers.Add([pscustomobject]@{
    Id         = 'mcp-wps-office'
    ServerName = 'wps-office'
    Command    = $nodeExe
    Args       = @($entryJs)
    Cwd        = $mcpDir
    Repo       = 'lc2panda/wps-skills (MIT)'
  })

  if (-not $SkipSkills) {
    $dshSkillsDir = Join-Path (Resolve-DshHome) 'skills'
    $srcSkillsDir = Join-Path $wpsRepoDir 'skills'
    if ((Test-Path $dshSkillsDir) -and (Test-Path $srcSkillsDir)) {
      foreach ($sk in @('wps-office', 'wps-word', 'wps-excel', 'wps-ppt')) {
        $src = Join-Path $srcSkillsDir $sk
        $dst = Join-Path $dshSkillsDir $sk
        if (Test-Path $src) {
          if (Test-Path $dst) { Remove-Item -Recurse -Force $dst }
          Copy-Item -Recurse -Force $src $dst
          Write-Host "  [Skill] Synced $sk -> $dst"
        }
      }
    }
  }
  Write-Host "[OK] wps-office MCP ready: $entryJs" -ForegroundColor Green
}

# ==============================================================================
# 2. MS Office 2016-2026 -> MIT Live COM Trio
# ==============================================================================
if ($wantMso) {
  Write-Host "`n=== Installing MS Office 2016-2026 Live MCP Trio (All MIT) ===" -ForegroundColor Green

  if (-not (Test-CommandExists 'npm')) { throw 'npm is required to install @negokaz/excel-mcp-server.' }
  $excelDir = Join-Path $InstallDir 'excel-mcp-server'
  New-Item -ItemType Directory -Force -Path $excelDir | Out-Null
  if (-not (Test-Path (Join-Path $excelDir 'package.json'))) {
    Write-Utf8NoBom (Join-Path $excelDir 'package.json') '{"name":"atp-excel-mcp","private":true}'
  }
  Invoke-CheckedCommand 'npm' @('--prefix', $excelDir, 'install', '--no-audit', '--no-fund', '@negokaz/excel-mcp-server') 'install @negokaz/excel-mcp-server'
  $excelBin = Join-Path $excelDir 'node_modules\.bin\excel-mcp-server.cmd'
  $installedServers.Add([pscustomobject]@{
    Id         = 'mcp-excel-live'
    ServerName = 'excel-live'
    Command    = 'cmd.exe'
    Args       = @('/c', $excelBin)
    Cwd        = $excelDir
    Repo       = 'negokaz/excel-mcp-server (MIT)'
  })
  Write-Host "[OK] excel-live MCP ready: $excelBin" -ForegroundColor Green

  $wordDir = Join-Path $InstallDir 'word-mcp-live'
  if (Test-CommandExists 'uv') {
    Invoke-CheckedCommand 'uv' @('venv', (Join-Path $wordDir '.venv'), '--allow-existing') 'uv venv word-mcp-live'
    Invoke-CheckedCommand 'uv' @('pip', 'install', '--python', (Join-Path $wordDir '.venv\Scripts\python.exe'), 'word-mcp-live') 'uv pip install word-mcp-live'
    $wordExe = Join-Path $wordDir '.venv\Scripts\word-mcp-live.exe'
    if (-not (Test-Path $wordExe)) {
      $wordExe = Join-Path $wordDir '.venv\Scripts\python.exe'
      $wordArgs = @('-m', 'office_word_mcp_server')
    } else {
      $wordArgs = @()
    }
    $installedServers.Add([pscustomobject]@{
      Id         = 'mcp-word-live'
      ServerName = 'word-live'
      Command    = $wordExe
      Args       = $wordArgs
      Cwd        = $wordDir
      Repo       = 'ykarapazar/word-mcp-live (MIT)'
    })
    Write-Host "[OK] word-live MCP ready: $wordExe" -ForegroundColor Green
  } else {
    Write-Host '[WARN] uv not found; skipping word-mcp-live (install via: pip install word-mcp-live)' -ForegroundColor Yellow
  }

  if ((Test-CommandExists 'git') -and (Test-CommandExists 'uv')) {
    $pptRepoDir = Join-Path $InstallDir 'ppt-mcp'
    if (Test-Path (Join-Path $pptRepoDir '.git')) {
      Invoke-CheckedCommand 'git' @('-C', $pptRepoDir, 'pull', '--ff-only') 'git pull ppt-mcp'
    } else {
      Invoke-CheckedCommand 'git' @('clone', '--depth', '1', 'https://github.com/ykuwai/ppt-mcp.git', $pptRepoDir) 'git clone ppt-mcp'
    }
    Invoke-CheckedCommand 'uv' @('venv', (Join-Path $pptRepoDir '.venv'), '--allow-existing') 'uv venv ppt-mcp'
    Invoke-CheckedCommand 'uv' @('pip', 'install', '--python', (Join-Path $pptRepoDir '.venv\Scripts\python.exe'), '-e', $pptRepoDir) 'uv pip install ppt-mcp'
    $pptPy = Join-Path $pptRepoDir '.venv\Scripts\python.exe'
    $installedServers.Add([pscustomobject]@{
      Id         = 'mcp-ppt-live'
      ServerName = 'ppt-live'
      Command    = $pptPy
      Args       = @('-m', 'src.server')
      Cwd        = $pptRepoDir
      Repo       = 'ykuwai/ppt-mcp (MIT)'
    })
    Write-Host "[OK] ppt-live MCP ready: $pptRepoDir" -ForegroundColor Green
  } else {
    Write-Host '[WARN] git or uv not found; skipping ykuwai/ppt-mcp' -ForegroundColor Yellow
  }
}

# ==============================================================================
# 3. Optional: Stage standalone DSH bundle (never mutates ~/.dsh/profiles/web)
# ==============================================================================
if ($ConfigureDsh -and $installedServers.Count -gt 0) {
  $stagedDir = Stage-DshOfficeBundle -BundleDir $DshBundleDir -Servers $installedServers.ToArray()
  Write-Host "`n[DSH] Staged standalone Office MCP bundle -> $stagedDir" -ForegroundColor Green
  Write-Host "[DSH] Install via DSH Plugins Manager (install_bundle) pointing to: $stagedDir" -ForegroundColor Cyan
}

# ==============================================================================
# 4. Print Standard MCP Config Snippet
# ==============================================================================
if ($installedServers.Count -gt 0) {
  Write-Host "`n=== Standard mcpServers JSON (Claude Code / Cursor / Generic MCP Clients) ===" -ForegroundColor Cyan
  $mcpMap = @{}
  foreach ($srv in $installedServers) {
    $mcpMap[$srv.ServerName] = @{
      command = $srv.Command
      args    = $srv.Args
      cwd     = $srv.Cwd
    }
  }
  @{ mcpServers = $mcpMap } | ConvertTo-Json -Depth 5
}
