<#
.SYNOPSIS
  Modular installer for cua-driver Windows UIA/Input MCP server.
  Supports offline bundle directory with SHA256 verification and online uv/pip fallback with retry.
  Strictly never touches host AI client configs.
#>
[CmdletBinding()]
param(
  [string]$InstallDir = '',
  [string]$OfflineBundleDir = '',
  [string]$ExpectedSha256 = '',
  [string]$PackageSpec = 'cua-driver',
  [int]$MaxRetries = 2
)

. (Join-Path $PSScriptRoot 'common.ps1')

$mcpRoot = Resolve-AtpMcpDepsDir -ExplicitDir $InstallDir
$cuaDir = Join-Path $mcpRoot 'cua-driver'
New-Item -ItemType Directory -Force -Path $cuaDir | Out-Null

$usedOffline = $false
if (-not [string]::IsNullOrWhiteSpace($OfflineBundleDir)) {
  $offlineCuaDir = Join-Path $OfflineBundleDir 'cua-driver'
  if (Test-Path -LiteralPath $offlineCuaDir -PathType Container) {
    $standaloneCandidate = Join-Path $offlineCuaDir 'cua-driver-mcp.exe'
    if ((-not [string]::IsNullOrWhiteSpace($ExpectedSha256)) -and (Test-Path -LiteralPath $standaloneCandidate -PathType Leaf)) {
      $null = Assert-AtpFileSha256 -Path $standaloneCandidate -ExpectedSha256 $ExpectedSha256
    }
    Copy-AtpDirectoryVerified -SourceDir $offlineCuaDir -DestDir $cuaDir
    $usedOffline = $true
  }
}

if (-not $usedOffline) {
  $venvDir = Join-Path $cuaDir '.venv'
  $venvPy = Join-Path $venvDir 'Scripts\python.exe'

  if (Test-AtpCommandExists -Name 'uv') {
    Invoke-AtpCheckedCommand -FilePath 'uv' -ArgumentList @('venv', $venvDir, '--allow-existing') -Context 'uv venv cua-driver'
    Invoke-AtpWithRetry -Context 'uv pip install cua-driver' -MaxRetries $MaxRetries -Action {
      Invoke-AtpCheckedCommand -FilePath 'uv' -ArgumentList @('pip', 'install', '--python', $venvPy, $PackageSpec) -Context 'uv pip install cua-driver'
    }
  } elseif (Test-AtpCommandExists -Name 'python') {
    if (-not (Test-Path -LiteralPath $venvPy -PathType Leaf)) {
      Invoke-AtpCheckedCommand -FilePath 'python' -ArgumentList @('-m', 'venv', $venvDir) -Context 'python -m venv cua-driver'
    }
    Invoke-AtpWithRetry -Context 'pip install cua-driver' -MaxRetries $MaxRetries -Action {
      Invoke-AtpCheckedCommand -FilePath $venvPy -ArgumentList @('-m', 'pip', 'install', '--disable-pip-version-check', $PackageSpec) -Context 'pip install cua-driver'
    }
  } else {
    throw 'Neither uv nor python was found on PATH. Install uv/Python or pass -OfflineBundleDir.'
  }
}

$standaloneExe = Join-Path $cuaDir 'cua-driver-mcp.exe'
$venvExe = Join-Path $cuaDir '.venv\Scripts\cua-driver-mcp.exe'
$venvPython = Join-Path $cuaDir '.venv\Scripts\python.exe'

$cmd = 'uvx'
$cmdArgs = @('cua-driver-mcp')
if (Test-Path -LiteralPath $standaloneExe -PathType Leaf) {
  $cmd = $standaloneExe
  $cmdArgs = @()
} elseif (Test-Path -LiteralPath $venvExe -PathType Leaf) {
  $cmd = $venvExe
  $cmdArgs = @()
} elseif (Test-Path -LiteralPath $venvPython -PathType Leaf) {
  $cmd = $venvPython
  $cmdArgs = @('-m', 'cua_driver')
}

[pscustomobject]@{
  id                = 'mcp-cua-driver'
  serverName        = 'cua-driver'
  command           = $cmd
  args              = $cmdArgs
  cwd               = $cuaDir
  usedOfflineBundle = $usedOffline
  repoLabel         = 'cua-driver (Windows UIA MCP)'
  timeoutMs         = 60000
} | ConvertTo-Json -Depth 5
