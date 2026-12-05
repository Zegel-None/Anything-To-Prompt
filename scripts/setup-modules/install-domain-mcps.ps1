<#
.SYNOPSIS
  Modular domain MCP ecosystem installer (MS Office, WPS Skills, SolidWorks Zegel-SW v2, AutoCAD MCP).
  Supports offline bundle fallback, transient network retries, and verified pywin32 resolution.
  Strictly never writes to any host AI client config file.
#>
[CmdletBinding()]
param(
  [ValidateSet('officeMcp', 'wpsSkills', 'zegelSw', 'autoCadMcp')]
  [string[]]$Components = @(),

  [string]$InstallDir = '',
  [string]$OfflineBundleDir = '',
  [string]$SwRepoPath = '',
  [string]$SwRepoUrl = '',
  [string]$AutoCadRepoPath = '',
  [string]$AutoCadRepoUrl = '',
  [string]$PythonPath = '',
  [string]$SkillsTargetDir = '',
  [switch]$SkipSkills,
  [int]$MaxRetries = 2
)

. (Join-Path $PSScriptRoot 'common.ps1')

function Test-AtpPyWin32Interpreter {
  param([string]$ExePath)
  if ([string]::IsNullOrWhiteSpace($ExePath) -or -not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    return $false
  }
  try {
    $null = & $ExePath -c "import win32com.client" 2>$null
    return ($LASTEXITCODE -eq 0)
  } catch {
    return $false
  }
}

function Resolve-AtpVerifiedPython {
  param(
    [string]$ExplicitPy,
    [string]$RepoRoot
  )
  $candidates = New-Object System.Collections.Generic.List[string]
  if (-not [string]::IsNullOrWhiteSpace($ExplicitPy)) {
    $candidates.Add($ExplicitPy.Trim())
  }
  if (-not [string]::IsNullOrWhiteSpace($RepoRoot)) {
    foreach ($rel in @('.venv\Scripts\python.exe', 'venv\Scripts\python.exe', 'mcp-server\.venv\Scripts\python.exe')) {
      $p = Join-Path $RepoRoot $rel
      if (Test-Path -LiteralPath $p -PathType Leaf) {
        $candidates.Add((Resolve-Path -LiteralPath $p).Path)
      }
    }
  }
  if ($env:VIRTUAL_ENV) {
    $vp = Join-Path $env:VIRTUAL_ENV 'Scripts\python.exe'
    if (Test-Path -LiteralPath $vp -PathType Leaf) {
      $candidates.Add((Resolve-Path -LiteralPath $vp).Path)
    }
  }
  foreach ($cmd in @(Get-Command -Name 'python' -All -ErrorAction SilentlyContinue)) {
    if ($cmd.Source -and (Test-Path -LiteralPath $cmd.Source -PathType Leaf)) {
      $candidates.Add($cmd.Source)
    }
  }

  $seen = New-Object System.Collections.Generic.HashSet[string]([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($cand in $candidates) {
    if (-not $seen.Add($cand)) { continue }
    if (Test-AtpPyWin32Interpreter -ExePath $cand) {
      return (Resolve-Path -LiteralPath $cand).Path
    }
  }
  throw 'No Python interpreter with pywin32 (win32com.client) found. Run pip install pywin32 or pass -PythonPath.'
}

$mcpRoot = Resolve-AtpMcpDepsDir -ExplicitDir $InstallDir
New-Item -ItemType Directory -Force -Path $mcpRoot | Out-Null

$installedSpecs = New-Object System.Collections.Generic.List[object]

foreach ($comp in $Components) {
  switch ($comp) {
    'officeMcp' {
      $offlineOffice = if ($OfflineBundleDir) { Join-Path $OfflineBundleDir 'office-mcp' } else { '' }
      if ($offlineOffice -and (Test-Path -LiteralPath $offlineOffice -PathType Container)) {
        Copy-AtpDirectoryVerified -SourceDir $offlineOffice -DestDir $mcpRoot
      } else {
        if (-not (Test-AtpCommandExists -Name 'npm')) {
          throw 'npm is required to install @negokaz/excel-mcp-server.'
        }
        $excelDir = Join-Path $mcpRoot 'excel-mcp-server'
        New-Item -ItemType Directory -Force -Path $excelDir | Out-Null
        $excelPkg = Join-Path $excelDir 'package.json'
        if (-not (Test-Path -LiteralPath $excelPkg -PathType Leaf)) {
          Write-AtpUtf8NoBom -Path $excelPkg -Content '{"name":"atp-excel-mcp","private":true}'
        }
        Invoke-AtpWithRetry -Context 'npm install @negokaz/excel-mcp-server' -MaxRetries $MaxRetries -Action {
          Invoke-AtpCheckedCommand -FilePath 'npm' -ArgumentList @('--prefix', $excelDir, 'install', '--no-audit', '--no-fund', '@negokaz/excel-mcp-server') -Context 'install excel-mcp-server'
        }

        if (Test-AtpCommandExists -Name 'uv') {
          $wordDir = Join-Path $mcpRoot 'word-mcp-live'
          $wordVenv = Join-Path $wordDir '.venv'
          $wordPy = Join-Path $wordVenv 'Scripts\python.exe'
          Invoke-AtpCheckedCommand -FilePath 'uv' -ArgumentList @('venv', $wordVenv, '--allow-existing') -Context 'uv venv word-mcp-live'
          Invoke-AtpWithRetry -Context 'uv pip install word-mcp-live' -MaxRetries $MaxRetries -Action {
            Invoke-AtpCheckedCommand -FilePath 'uv' -ArgumentList @('pip', 'install', '--python', $wordPy, 'word-mcp-live') -Context 'install word-mcp-live'
          }

          if (Test-AtpCommandExists -Name 'git') {
            $pptDir = Join-Path $mcpRoot 'ppt-mcp'
            if (Test-Path -LiteralPath (Join-Path $pptDir '.git') -PathType Container) {
              Invoke-AtpWithRetry -Context 'git pull ppt-mcp' -MaxRetries $MaxRetries -Action {
                Invoke-AtpCheckedCommand -FilePath 'git' -ArgumentList @('-C', $pptDir, 'pull', '--ff-only') -Context 'git pull ppt-mcp'
              }
            } else {
              Invoke-AtpWithRetry -Context 'git clone ppt-mcp' -MaxRetries $MaxRetries -Action {
                Invoke-AtpCheckedCommand -FilePath 'git' -ArgumentList @('clone', '--depth', '1', 'https://github.com/ykuwai/ppt-mcp.git', $pptDir) -Context 'git clone ppt-mcp'
              }
            }
            $pptVenv = Join-Path $pptDir '.venv'
            $pptPy = Join-Path $pptVenv 'Scripts\python.exe'
            Invoke-AtpCheckedCommand -FilePath 'uv' -ArgumentList @('venv', $pptVenv, '--allow-existing') -Context 'uv venv ppt-mcp'
            Invoke-AtpWithRetry -Context 'uv pip install ppt-mcp' -MaxRetries $MaxRetries -Action {
              Invoke-AtpCheckedCommand -FilePath 'uv' -ArgumentList @('pip', 'install', '--python', $pptPy, '-e', $pptDir) -Context 'install ppt-mcp'
            }
          }
        }
      }

      $excelBin = Join-Path $mcpRoot 'excel-mcp-server\node_modules\.bin\excel-mcp-server.cmd'
      $installedSpecs.Add([pscustomobject]@{
        id         = 'mcp-excel-live'
        serverName = 'excel-live'
        command    = 'cmd.exe'
        args       = @('/c', $excelBin)
        cwd        = (Join-Path $mcpRoot 'excel-mcp-server')
        repoLabel  = 'negokaz/excel-mcp-server (MIT)'
        timeoutMs  = 120000
      })

      $wordDirFinal = Join-Path $mcpRoot 'word-mcp-live'
      $wordExe = Join-Path $wordDirFinal '.venv\Scripts\word-mcp-live.exe'
      $wordPyFinal = Join-Path $wordDirFinal '.venv\Scripts\python.exe'
      if (Test-Path -LiteralPath $wordExe -PathType Leaf) {
        $installedSpecs.Add([pscustomobject]@{
          id         = 'mcp-word-live'
          serverName = 'word-live'
          command    = $wordExe
          args       = @()
          cwd        = $wordDirFinal
          repoLabel  = 'ykarapazar/word-mcp-live (MIT)'
          timeoutMs  = 120000
        })
      } elseif (Test-Path -LiteralPath $wordPyFinal -PathType Leaf) {
        $installedSpecs.Add([pscustomobject]@{
          id         = 'mcp-word-live'
          serverName = 'word-live'
          command    = $wordPyFinal
          args       = @('-m', 'office_word_mcp_server')
          cwd        = $wordDirFinal
          repoLabel  = 'ykarapazar/word-mcp-live (MIT)'
          timeoutMs  = 120000
        })
      }

      $pptDirFinal = Join-Path $mcpRoot 'ppt-mcp'
      $pptPyFinal = Join-Path $pptDirFinal '.venv\Scripts\python.exe'
      if (Test-Path -LiteralPath $pptPyFinal -PathType Leaf) {
        $installedSpecs.Add([pscustomobject]@{
          id         = 'mcp-ppt-live'
          serverName = 'ppt-live'
          command    = $pptPyFinal
          args       = @('-m', 'src.server')
          cwd        = $pptDirFinal
          repoLabel  = 'ykuwai/ppt-mcp (MIT)'
          timeoutMs  = 120000
        })
      }
    }

    'wpsSkills' {
      $wpsRepoDir = Join-Path $mcpRoot 'wps-skills'
      $offlineWps = if ($OfflineBundleDir) { Join-Path $OfflineBundleDir 'wps-skills' } else { '' }
      if ($offlineWps -and (Test-Path -LiteralPath $offlineWps -PathType Container)) {
        Copy-AtpDirectoryVerified -SourceDir $offlineWps -DestDir $wpsRepoDir
      } else {
        if (-not (Test-AtpCommandExists -Name 'git')) { throw 'git is required to install lc2panda/wps-skills.' }
        if (-not (Test-AtpCommandExists -Name 'node') -or -not (Test-AtpCommandExists -Name 'npm')) {
          throw 'Node.js & npm are required to build wps-skills.'
        }
        if (Test-Path -LiteralPath (Join-Path $wpsRepoDir '.git') -PathType Container) {
          Invoke-AtpWithRetry -Context 'git pull wps-skills' -MaxRetries $MaxRetries -Action {
            Invoke-AtpCheckedCommand -FilePath 'git' -ArgumentList @('-C', $wpsRepoDir, 'pull', '--ff-only') -Context 'git pull wps-skills'
          }
        } else {
          Invoke-AtpWithRetry -Context 'git clone wps-skills' -MaxRetries $MaxRetries -Action {
            Invoke-AtpCheckedCommand -FilePath 'git' -ArgumentList @('clone', '--depth', '1', 'https://github.com/lc2panda/wps-skills.git', $wpsRepoDir) -Context 'git clone wps-skills'
          }
        }
        $wpsMcpDir = Join-Path $wpsRepoDir 'wps-office-mcp'
        Push-Location $wpsMcpDir
        try {
          Invoke-AtpWithRetry -Context 'npm install wps-office-mcp' -MaxRetries $MaxRetries -Action {
            Invoke-AtpCheckedCommand -FilePath 'npm' -ArgumentList @('install', '--no-audit', '--no-fund') -Context 'npm install wps-office-mcp'
          }
          Invoke-AtpCheckedCommand -FilePath 'npm' -ArgumentList @('run', 'build') -Context 'npm run build wps-office-mcp'
        } finally {
          Pop-Location
        }
      }

      $wpsMcpFinal = Join-Path $wpsRepoDir 'wps-office-mcp'
      $entryJs = Join-Path $wpsMcpFinal 'dist\index.js'
      if (-not (Test-Path -LiteralPath $entryJs -PathType Leaf)) {
        throw "Built WPS MCP entry script not found: $entryJs"
      }

      if ((-not $SkipSkills) -and (-not [string]::IsNullOrWhiteSpace($SkillsTargetDir))) {
        $srcSkills = Join-Path $wpsRepoDir 'skills'
        if (Test-Path -LiteralPath $srcSkills -PathType Container) {
          New-Item -ItemType Directory -Force -Path $SkillsTargetDir | Out-Null
          foreach ($sk in @('wps-office', 'wps-word', 'wps-excel', 'wps-ppt')) {
            $s = Join-Path $srcSkills $sk
            $d = Join-Path $SkillsTargetDir $sk
            if (Test-Path -LiteralPath $s -PathType Container) {
              if (Test-Path -LiteralPath $d) { Remove-Item -LiteralPath $d -Recurse -Force }
              Copy-Item -LiteralPath $s -Destination $d -Recurse -Force
            }
          }
        }
      }

      $nodeCmd = if (Test-AtpCommandExists -Name 'node') { (Get-Command -Name 'node').Source } else { 'node' }
      $installedSpecs.Add([pscustomobject]@{
        id         = 'mcp-wps-office'
        serverName = 'wps-office'
        command    = $nodeCmd
        args       = @($entryJs)
        cwd        = $wpsMcpFinal
        repoLabel  = 'lc2panda/wps-skills (MIT)'
        timeoutMs  = 120000
      })
    }

    'zegelSw' {
      $swDefaultDir = Join-Path $mcpRoot 'zegel-sw-v2'
      $offlineSw = if ($OfflineBundleDir) { Join-Path $OfflineBundleDir 'zegel-sw' } else { '' }
      $resolvedSwRepo = ''

      if (-not [string]::IsNullOrWhiteSpace($SwRepoPath)) {
        if (-not (Test-Path -LiteralPath (Join-Path $SwRepoPath 'mcp-server\server.py') -PathType Leaf)) {
          throw "Specified -SwRepoPath is missing mcp-server\server.py: $SwRepoPath"
        }
        $resolvedSwRepo = (Resolve-Path -LiteralPath $SwRepoPath).Path
      } elseif ($offlineSw -and (Test-Path -LiteralPath $offlineSw -PathType Container)) {
        Copy-AtpDirectoryVerified -SourceDir $offlineSw -DestDir $swDefaultDir
        $resolvedSwRepo = (Resolve-Path -LiteralPath $swDefaultDir).Path
      } elseif (-not [string]::IsNullOrWhiteSpace($env:SOLIDWORKS_MCP_REPO) -and (Test-Path -LiteralPath (Join-Path $env:SOLIDWORKS_MCP_REPO 'mcp-server\server.py') -PathType Leaf)) {
        $resolvedSwRepo = (Resolve-Path -LiteralPath $env:SOLIDWORKS_MCP_REPO).Path
      } elseif (Test-Path -LiteralPath (Join-Path $swDefaultDir 'mcp-server\server.py') -PathType Leaf) {
        $resolvedSwRepo = (Resolve-Path -LiteralPath $swDefaultDir).Path
      } else {
        $cloneUrl = if (-not [string]::IsNullOrWhiteSpace($SwRepoUrl)) { $SwRepoUrl.Trim() } else { [string]$env:SOLIDWORKS_MCP_REPO_URL }
        if ([string]::IsNullOrWhiteSpace($cloneUrl)) {
          throw 'SolidWorks MCP repository not found locally. Provide -SwRepoPath, -OfflineBundleDir, or -SwRepoUrl.'
        }
        if (-not (Test-AtpCommandExists -Name 'git')) {
          throw 'git is required to clone Zegel-SW v2 repository.'
        }
        Invoke-AtpWithRetry -Context 'git clone zegel-sw-v2' -MaxRetries $MaxRetries -Action {
          Invoke-AtpCheckedCommand -FilePath 'git' -ArgumentList @('clone', '--depth', '1', $cloneUrl, $swDefaultDir) -Context 'git clone zegel-sw-v2'
        }
        $resolvedSwRepo = (Resolve-Path -LiteralPath $swDefaultDir).Path
      }

      $swServerPy = Join-Path $resolvedSwRepo 'mcp-server\server.py'
      if (-not (Test-Path -LiteralPath $swServerPy -PathType Leaf)) {
        throw "SolidWorks MCP server entry not found: $swServerPy"
      }
      $swPy = Resolve-AtpVerifiedPython -ExplicitPy $PythonPath -RepoRoot $resolvedSwRepo
      $installedSpecs.Add([pscustomobject]@{
        id         = 'mcp-solidworks'
        serverName = 'solidworks'
        command    = $swPy
        args       = @($swServerPy)
        cwd        = $resolvedSwRepo
        repoLabel  = 'Zegel-SW v2 (MIT)'
        timeoutMs  = 180000
      })
    }

    'autoCadMcp' {
      $cadDefaultDir = Join-Path $mcpRoot 'autocad-mcp'
      $offlineCad = if ($OfflineBundleDir) { Join-Path $OfflineBundleDir 'autocad-mcp' } else { '' }
      $resolvedCadRepo = ''

      if (-not [string]::IsNullOrWhiteSpace($AutoCadRepoPath)) {
        if (-not (Test-Path -LiteralPath (Join-Path $AutoCadRepoPath 'server.py') -PathType Leaf)) {
          throw "Specified -AutoCadRepoPath is missing server.py: $AutoCadRepoPath"
        }
        $resolvedCadRepo = (Resolve-Path -LiteralPath $AutoCadRepoPath).Path
      } elseif ($offlineCad -and (Test-Path -LiteralPath $offlineCad -PathType Container)) {
        Copy-AtpDirectoryVerified -SourceDir $offlineCad -DestDir $cadDefaultDir
        $resolvedCadRepo = (Resolve-Path -LiteralPath $cadDefaultDir).Path
      } elseif (-not [string]::IsNullOrWhiteSpace($env:AUTOCAD_MCP_REPO) -and (Test-Path -LiteralPath (Join-Path $env:AUTOCAD_MCP_REPO 'server.py') -PathType Leaf)) {
        $resolvedCadRepo = (Resolve-Path -LiteralPath $env:AUTOCAD_MCP_REPO).Path
      } elseif (Test-Path -LiteralPath (Join-Path $cadDefaultDir 'server.py') -PathType Leaf) {
        $resolvedCadRepo = (Resolve-Path -LiteralPath $cadDefaultDir).Path
      } else {
        $cadCloneUrl = if (-not [string]::IsNullOrWhiteSpace($AutoCadRepoUrl)) { $AutoCadRepoUrl.Trim() } else { [string]$env:AUTOCAD_MCP_REPO_URL }
        if ([string]::IsNullOrWhiteSpace($cadCloneUrl)) {
          throw 'AutoCAD MCP repository not found locally. Provide -AutoCadRepoPath, -OfflineBundleDir, or -AutoCadRepoUrl.'
        }
        if (-not (Test-AtpCommandExists -Name 'git')) {
          throw 'git is required to clone AutoCAD MCP repository.'
        }
        Invoke-AtpWithRetry -Context 'git clone autocad-mcp' -MaxRetries $MaxRetries -Action {
          Invoke-AtpCheckedCommand -FilePath 'git' -ArgumentList @('clone', '--depth', '1', $cadCloneUrl, $cadDefaultDir) -Context 'git clone autocad-mcp'
        }
        $resolvedCadRepo = (Resolve-Path -LiteralPath $cadDefaultDir).Path
      }

      $cadServerPy = Join-Path $resolvedCadRepo 'server.py'
      if (-not (Test-Path -LiteralPath $cadServerPy -PathType Leaf)) {
        throw "AutoCAD MCP server entry not found: $cadServerPy"
      }
      $cadPy = Resolve-AtpVerifiedPython -ExplicitPy $PythonPath -RepoRoot $resolvedCadRepo
      $installedSpecs.Add([pscustomobject]@{
        id         = 'mcp-autocad'
        serverName = 'autocad'
        command    = $cadPy
        args       = @($cadServerPy)
        cwd        = $resolvedCadRepo
        repoLabel  = 'autocad-mcp (COM Live)'
        timeoutMs  = 120000
      })
    }
  }
}

ConvertTo-Json -InputObject @($installedSpecs.ToArray()) -Depth 5
