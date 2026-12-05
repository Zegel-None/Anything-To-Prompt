<#
.SYNOPSIS
  Read-only host environment detector for Anything-to-Prompt Setup Wizard.
  Outputs camelCase HostEnvironmentReport JSON matching apps/setup-wizard/src-tauri/src/types.rs.
#>
[CmdletBinding()]
param(
  [string]$HomeDir = $env:USERPROFILE,
  [switch]$AsJson
)

. (Join-Path $PSScriptRoot 'common.ps1')

function Test-PythonPyWin32 {
  if (-not (Test-AtpCommandExists -Name 'python')) {
    return $false
  }
  try {
    $null = & python -c "import win32com.client" 2>$null
    return ($LASTEXITCODE -eq 0)
  } catch {
    return $false
  }
}

function Test-MsOfficeInstalled {
  foreach ($exe in @('WINWORD.EXE', 'excel.exe', 'powerpnt.exe')) {
    foreach ($root in @(
      'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths',
      'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths'
    )) {
      if (Test-Path "$root\$exe") {
        return $true
      }
    }
  }
  return $false
}

function Test-WpsInstalled {
  if ($env:LOCALAPPDATA) {
    $wpsLocal = Join-Path $env:LOCALAPPDATA 'Kingsoft\WPS Office'
    if (Test-Path -LiteralPath $wpsLocal -PathType Container) {
      return $true
    }
  }
  foreach ($prog in @('KWPS.Application', 'KET.Application', 'KWPP.Application')) {
    if (Test-Path "Registry::HKEY_CLASSES_ROOT\$prog") {
      return $true
    }
  }
  return $false
}

function Test-SolidWorksInstalled {
  if (-not [string]::IsNullOrWhiteSpace($env:SOLIDWORKS_MCP_REPO) -and (Test-Path -LiteralPath $env:SOLIDWORKS_MCP_REPO)) {
    return $true
  }
  if (Test-Path -LiteralPath 'C:\Program Files\SOLIDWORKS Corp' -PathType Container) {
    return $true
  }
  if ((Test-Path 'HKLM:\SOFTWARE\SolidWorks') -or (Test-Path 'Registry::HKEY_CLASSES_ROOT\SldWorks.Application')) {
    return $true
  }
  return $false
}

function Test-AutoCadInstalled {
  if (Test-Path -LiteralPath 'C:\Program Files\Autodesk' -PathType Container) {
    $acadDirs = @(Get-ChildItem -LiteralPath 'C:\Program Files\Autodesk' -Directory -Filter 'AutoCAD*' -ErrorAction SilentlyContinue)
    if ($acadDirs.Count -gt 0) {
      return $true
    }
  }
  if ((Test-Path 'HKLM:\SOFTWARE\Autodesk\AutoCAD') -or (Test-Path 'Registry::HKEY_CLASSES_ROOT\AutoCAD.Application')) {
    return $true
  }
  return $false
}

$hasNode = Test-AtpCommandExists -Name 'node'
$hasNpm = Test-AtpCommandExists -Name 'npm'
$hasPython = Test-AtpCommandExists -Name 'python'
$hasPywin32 = if ($hasPython) { Test-PythonPyWin32 } else { $false }
$hasUv = Test-AtpCommandExists -Name 'uv'
$hasGit = Test-AtpCommandExists -Name 'git'
$hasMsOffice = Test-MsOfficeInstalled
$hasWps = Test-WpsInstalled
$hasSolidworks = Test-SolidWorksInstalled
$hasAutocad = Test-AutoCadInstalled

$detectedHarnesses = New-Object System.Collections.Generic.List[string]
$dshHome = if (-not [string]::IsNullOrWhiteSpace($env:DSH_HOME)) { $env:DSH_HOME.Trim() } elseif ($HomeDir) { Join-Path $HomeDir '.dsh' } else { '' }
if (($dshHome -and (Test-Path -LiteralPath $dshHome -PathType Container)) -or (Test-AtpCommandExists -Name 'dsh')) {
  $detectedHarnesses.Add('dsh')
}
if (($HomeDir -and (Test-Path -LiteralPath (Join-Path $HomeDir '.gemini\antigravity') -PathType Container)) -or (Test-AtpCommandExists -Name 'agy')) {
  $detectedHarnesses.Add('antigravity')
}
if (($HomeDir -and (Test-Path -LiteralPath (Join-Path $HomeDir '.codex') -PathType Container)) -or (Test-AtpCommandExists -Name 'codex')) {
  $detectedHarnesses.Add('codex')
}
if (($HomeDir -and ((Test-Path -LiteralPath (Join-Path $HomeDir '.claude') -PathType Container) -or (Test-Path -LiteralPath (Join-Path $HomeDir '.claude.json') -PathType Leaf))) -or (Test-AtpCommandExists -Name 'claude')) {
  $detectedHarnesses.Add('claudeCode')
}

$recommended = New-Object System.Collections.Generic.List[string]
$recommended.Add('atpCore')
$recommended.Add('dshDesktop')
$recommended.Add('cuaDriver')

$notes = New-Object System.Collections.Generic.List[string]
if (-not $hasUv) {
  $notes.Add('未检测到 uv：cua-driver 与 Python 虚拟环境类 MCP 在线安装建议配备 uv（或使用离线扩展包）')
}
if ($hasMsOffice) {
  $recommended.Add('officeMcp')
  $notes.Add('已检测到 Microsoft Office，自动推荐启用 Office 实时协同套件')
}
if ($hasWps) {
  $recommended.Add('wpsSkills')
  $notes.Add('已检测到 WPS Office，自动推荐启用 WPS 实时协同与技能包')
}
if ($hasSolidworks) {
  $recommended.Add('zegelSw')
  $notes.Add('已检测到 SolidWorks，自动推荐启用 Zegel-SW v2 参数化建模插件')
}
if ($hasAutocad) {
  $recommended.Add('autoCadMcp')
  $notes.Add('已检测到 AutoCAD，自动推荐启用 AutoCAD 图纸操控 MCP')
}

$report = [pscustomobject]@{
  hasNode               = $hasNode
  hasNpm                = $hasNpm
  hasPython             = $hasPython
  hasPywin32            = $hasPywin32
  hasUv                 = $hasUv
  hasGit                = $hasGit
  hasMsOffice           = $hasMsOffice
  hasWps                = $hasWps
  hasSolidworks         = $hasSolidworks
  hasAutocad            = $hasAutocad
  detectedHarnesses     = $detectedHarnesses.ToArray()
  recommendedComponents = $recommended.ToArray()
  notes                 = $notes.ToArray()
}

if ($AsJson) {
  $report | ConvertTo-Json -Depth 5
} else {
  $report
}
