#!/usr/bin/env pwsh
<#
.SYNOPSIS
  Offline characterization & regression tests for scripts/install-{office-mcp,solidworks-mcp,plugins}.ps1.
  Runs strictly inside an isolated $env:TEMP sandbox and never reads/writes ~/.dsh or user workspaces.
#>
$ErrorActionPreference = 'Stop'

$officeScript = Join-Path $PSScriptRoot 'install-office-mcp.ps1'
$swScript = Join-Path $PSScriptRoot 'install-solidworks-mcp.ps1'
$pluginsScript = Join-Path $PSScriptRoot 'install-plugins.ps1'

$script:passed = 0
$script:failed = 0

function Assert-True([bool]$Condition, [string]$Message) {
  if (-not $Condition) {
    throw "Assertion failed: $Message"
  }
}

function Assert-Equal($Actual, $Expected, [string]$Message) {
  if ($Actual -ne $Expected) {
    throw "Assertion failed ($Message): expected='$Expected', actual='$Actual'"
  }
}

function Assert-Match([string]$Text, [string]$Pattern, [string]$Message) {
  if ($Text -notmatch $Pattern) {
    throw "Assertion failed ($Message): pattern '$Pattern' did not match."
  }
}

function Invoke-Test([string]$Name, [scriptblock]$Body) {
  try {
    & $Body
    $script:passed++
    Write-Host "[PASS] $Name" -ForegroundColor Green
  } catch {
    $script:failed++
    Write-Host "[FAIL] $Name :: $($_.Exception.Message)" -ForegroundColor Red
  }
}

function Parse-ScriptAst([string]$Path) {
  $tokens = $null
  $errors = $null
  $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$tokens, [ref]$errors)
  return [pscustomobject]@{
    Ast    = $ast
    Tokens = $tokens
    Errors = @($errors)
  }
}

function Import-AstFunction([System.Management.Automation.Language.ScriptBlockAst]$Ast, [string]$FunctionName) {
  $fnAst = $Ast.FindAll(
    { param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $FunctionName },
    $false
  ) | Select-Object -First 1
  if (-not $fnAst) {
    throw "Function '$FunctionName' not found in AST."
  }
  return [scriptblock]::Create($fnAst.Extent.Text)
}

$sandbox = Join-Path ([System.IO.Path]::GetTempPath()) ("atp-test-install-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $sandbox | Out-Null

try {
  Invoke-Test 'AST parse succeeds with 0 syntax errors for all 3 install scripts' {
    foreach ($path in @($officeScript, $swScript, $pluginsScript)) {
      Assert-True (Test-Path $path) "Script exists: $path"
      $parsed = Parse-ScriptAst $path
      Assert-Equal $parsed.Errors.Count 0 "Zero AST errors for $(Split-Path -Leaf $path)"
    }
  }

  Invoke-Test 'install-office-mcp.ps1 exposes expected parameters and Test-CommandExists works' {
    $parsed = Parse-ScriptAst $officeScript
    $paramNames = @($parsed.Ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
    foreach ($expected in @('Suite', 'InstallDir', 'ConfigureDsh', 'SkipSkills')) {
      Assert-True ($paramNames -contains $expected) "install-office-mcp.ps1 param -$expected"
    }

    $fnDef = Import-AstFunction $parsed.Ast 'Test-CommandExists'
    . $fnDef
    Assert-True (Test-CommandExists 'pwsh') 'pwsh command exists'
    Assert-True (-not (Test-CommandExists 'definitely-nonexistent-atp-cmd-9f8e7d')) 'bogus command returns false'
  }

  Invoke-Test 'install-solidworks-mcp.ps1 exposes expected parameters and helpers' {
    $parsed = Parse-ScriptAst $swScript
    $paramNames = @($parsed.Ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
    foreach ($expected in @('RepoPath', 'InstallDir', 'PythonPath', 'DshPatchPath', 'ConfigureDsh', 'ForceUpdate', 'ConfigureExternalClients')) {
      Assert-True ($paramNames -contains $expected) "install-solidworks-mcp.ps1 param -$expected"
    }

    $testPyDef = Import-AstFunction $parsed.Ast 'Test-PythonHasPyWin32'
    . $testPyDef
    Assert-True (-not (Test-PythonHasPyWin32 -ExePath '')) 'empty python path returns false'
    Assert-True (-not (Test-PythonHasPyWin32 -ExePath (Join-Path $sandbox 'missing-python.exe'))) 'missing python path returns false'
  }

  Invoke-Test 'Resolve-SolidWorksMcpRepo resolves explicit sandbox repo without network or user paths' {
    $parsed = Parse-ScriptAst $swScript
    $resolveDef = Import-AstFunction $parsed.Ast 'Resolve-SolidWorksMcpRepo'
    . $resolveDef

    $fakeRepo = Join-Path $sandbox 'fake-sw-repo'
    $mcpDir = Join-Path $fakeRepo 'mcp-server'
    New-Item -ItemType Directory -Force -Path $mcpDir | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $mcpDir 'server.py'), "# stub`n", [System.Text.UTF8Encoding]::new($false))

    $resolved = Resolve-SolidWorksMcpRepo -ExplicitRepo $fakeRepo -DefaultInstall (Join-Path $sandbox 'unused-default')
    Assert-Equal $resolved (Resolve-Path $fakeRepo).Path 'resolves explicit sandbox repo path'
  }

  Invoke-Test 'Upsert-DshSolidWorksPatch appends, preserves sibling MCPs, and force-updates idempotently' {
    $parsed = Parse-ScriptAst $swScript
    $upsertDef = Import-AstFunction $parsed.Ast 'Upsert-DshSolidWorksPatch'
    . $upsertDef

    $patchFile = Join-Path $sandbox 'cordis.patch.yml'
    $initialYaml = @"
- insert:
    - id: mcp-weknora
      name: "@deepseek-ai/dsh-mcp-client"
      config:
        transport: stdio
        serverName: weknora
"@
    [System.IO.File]::WriteAllText($patchFile, $initialYaml, [System.Text.UTF8Encoding]::new($false))

    $py1 = Join-Path $sandbox "O'Brien\python.exe"
    $srv1 = Join-Path $sandbox 'repo1\mcp-server\server.py'
    $cwd1 = Join-Path $sandbox 'repo1'

    # 1. First insert
    Upsert-DshSolidWorksPatch -PatchFile $patchFile -PythonExe $py1 -ServerScript $srv1 -RepoRoot $cwd1 -ReplaceExisting $false
    $after1 = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Match $after1 '(?m)^\s*-\s*id:\s*mcp-weknora\b' 'preserves sibling mcp-weknora after insert'
    Assert-Equal ([regex]::Matches($after1, '(?m)^\s*-\s*id:\s*mcp-solidworks\b').Count) 1 'exactly one mcp-solidworks block'
    Assert-Match $after1 "O''Brien" 'escapes single quote in YAML command path'

    # 2. Idempotent re-run without ForceUpdate
    $py2 = Join-Path $sandbox 'env2\python.exe'
    $srv2 = Join-Path $sandbox 'repo2\mcp-server\server.py'
    $cwd2 = Join-Path $sandbox 'repo2'
    Upsert-DshSolidWorksPatch -PatchFile $patchFile -PythonExe $py2 -ServerScript $srv2 -RepoRoot $cwd2 -ReplaceExisting $false
    $after2 = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Equal ([regex]::Matches($after2, '(?m)^\s*-\s*id:\s*mcp-solidworks\b').Count) 1 'idempotent without ForceUpdate'
    Assert-Match $after2 "O''Brien" 'keeps existing path when ReplaceExisting is false'

    # 3. ForceUpdate replaces only mcp-solidworks block
    Upsert-DshSolidWorksPatch -PatchFile $patchFile -PythonExe $py2 -ServerScript $srv2 -RepoRoot $cwd2 -ReplaceExisting $true
    $after3 = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Match $after3 '(?m)^\s*-\s*id:\s*mcp-weknora\b' 'preserves sibling mcp-weknora after ForceUpdate'
    Assert-Equal ([regex]::Matches($after3, '(?m)^\s*-\s*id:\s*mcp-solidworks\b').Count) 1 'still one mcp-solidworks block after ForceUpdate'
    Assert-Match $after3 ([regex]::Escape($py2)) 'updates python path on ForceUpdate'
    Assert-True ($after3 -notmatch "O''Brien") 'removes old python path on ForceUpdate'
  }

  Invoke-Test 'install-plugins.ps1 fails fast with clear error when -SourceExe does not exist' {
    $missingExe = Join-Path $sandbox 'does-not-exist\anything-to-prompt.exe'
    $out = & pwsh -NoProfile -File $pluginsScript -SourceExe $missingExe 2>&1 | Out-String
    Assert-True ($LASTEXITCODE -ne 0) 'non-zero exit code for missing -SourceExe'
    Assert-Match $out 'anything-to-prompt\.exe not found' 'clear missing executable message'
  }

  Invoke-Test 'install-plugins.ps1 AST registers --install-plugins and --ensure-running flags' {
    $parsed = Parse-ScriptAst $pluginsScript
    $paramNames = @($parsed.Ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
    Assert-True ($paramNames -contains 'SourceExe') 'install-plugins.ps1 declares -SourceExe'
    $raw = Get-Content -Raw -Encoding UTF8 $pluginsScript
    Assert-Match $raw '--install-plugins' 'invokes --install-plugins'
    Assert-Match $raw '--ensure-running' 'invokes --ensure-running'
  }

  Invoke-Test 'install-office-mcp.ps1 respects DSH_HOME, writes UTF-8 without BOM, and checks native exit codes' {
    $parsed = Parse-ScriptAst $officeScript
    . (Import-AstFunction $parsed.Ast 'Resolve-DshHome')
    . (Import-AstFunction $parsed.Ast 'Write-Utf8NoBom')
    . (Import-AstFunction $parsed.Ast 'Invoke-CheckedCommand')

    $origDsh = $env:DSH_HOME
    try {
      $customDsh = Join-Path $sandbox 'custom-dsh-home'
      $env:DSH_HOME = $customDsh
      Assert-Equal (Resolve-DshHome) $customDsh 'Resolve-DshHome prefers env:DSH_HOME'

      $env:DSH_HOME = ''
      Assert-Equal (Resolve-DshHome) (Join-Path $env:USERPROFILE '.dsh') 'Resolve-DshHome falls back to USERPROFILE/.dsh'
    } finally {
      $env:DSH_HOME = $origDsh
    }

    $pkgPath = Join-Path $sandbox 'office-pkg.json'
    Write-Utf8NoBom $pkgPath '{"name":"atp-excel-mcp","private":true}'
    $rawBytes = [System.IO.File]::ReadAllBytes($pkgPath)
    $hasBom = ($rawBytes.Length -ge 3 -and $rawBytes[0] -eq 0xEF -and $rawBytes[1] -eq 0xBB -and $rawBytes[2] -eq 0xBF)
    Assert-True (-not $hasBom) 'Write-Utf8NoBom writes 0 BOM bytes'

    $threw = $false
    try {
      Invoke-CheckedCommand 'pwsh' @('-NoProfile', '-Command', 'exit 7') 'failing native cmd'
    } catch {
      $threw = $_.Exception.Message -match 'exit=7'
    }
    Assert-True $threw 'Invoke-CheckedCommand throws with exit code on non-zero exit'
  }

  Invoke-Test 'install-solidworks-mcp.ps1 removes personal paths, uses SOLIDWORKS_MCP_REPO, and writes no-BOM + backup' {
    $rawSw = Get-Content -Raw -Encoding UTF8 $swScript
    Assert-True ($rawSw -notmatch 'D:\\Agent-Studio') 'no hardcoded personal D:\Agent-Studio path'
    Assert-True ($rawSw -notmatch 'Set-Content\s+-Path\s+\$PatchFile\s+-Value') 'no BOM-prone Set-Content on cordis.patch.yml'

    $parsed = Parse-ScriptAst $swScript
    . (Import-AstFunction $parsed.Ast 'Resolve-SolidWorksMcpRepo')
    . (Import-AstFunction $parsed.Ast 'Upsert-DshSolidWorksPatch')

    $envRepo = Join-Path $sandbox 'env-sw-repo'
    New-Item -ItemType Directory -Force -Path (Join-Path $envRepo 'mcp-server') | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $envRepo 'mcp-server\server.py'), "# stub`n", [System.Text.UTF8Encoding]::new($false))

    $origSwEnv = $env:SOLIDWORKS_MCP_REPO
    $origSwUrl = $env:SOLIDWORKS_MCP_REPO_URL
    try {
      $env:SOLIDWORKS_MCP_REPO = $envRepo
      $env:SOLIDWORKS_MCP_REPO_URL = ''
      $resolvedEnv = Resolve-SolidWorksMcpRepo -ExplicitRepo '' -DefaultInstall (Join-Path $sandbox 'nonexistent-default')
      Assert-Equal $resolvedEnv (Resolve-Path $envRepo).Path 'resolves SOLIDWORKS_MCP_REPO env var'

      $badExplicitThrew = $false
      try {
        $null = Resolve-SolidWorksMcpRepo -ExplicitRepo (Join-Path $sandbox 'invalid-explicit') -DefaultInstall (Join-Path $sandbox 'nonexistent-default')
      } catch {
        $badExplicitThrew = $_.Exception.Message -match 'mcp-server\\server\.py'
      }
      Assert-True $badExplicitThrew 'invalid -RepoPath throws clear error'
    } finally {
      $env:SOLIDWORKS_MCP_REPO = $origSwEnv
      $env:SOLIDWORKS_MCP_REPO_URL = $origSwUrl
    }

    $patchFile = Join-Path $sandbox 'nobom-cordis.patch.yml'
    [System.IO.File]::WriteAllText($patchFile, "- insert:`n    - id: mcp-weknora`n", [System.Text.UTF8Encoding]::new($false))
    Upsert-DshSolidWorksPatch -PatchFile $patchFile -PythonExe 'C:\py\python.exe' -ServerScript 'C:\sw\server.py' -RepoRoot 'C:\sw' -ReplaceExisting $false
    $bytes = [System.IO.File]::ReadAllBytes($patchFile)
    $hasBom = ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF)
    Assert-True (-not $hasBom) 'Upsert-DshSolidWorksPatch writes UTF-8 without BOM'
    $backups = @(Get-ChildItem -Path $sandbox -Filter 'nobom-cordis.patch.yml.bak-*-before-solidworks-mcp')
    Assert-True ($backups.Count -ge 1) 'Upsert-DshSolidWorksPatch creates backup before modifying cordis.patch.yml'
  }

  Invoke-Test 'install-plugins.ps1 Copy-CompanionBinary is idempotent and cleans stale .old.* leftovers' {
    $parsed = Parse-ScriptAst $pluginsScript
    . (Import-AstFunction $parsed.Ast 'Resolve-CompanionInstallDir')
    . (Import-AstFunction $parsed.Ast 'Copy-CompanionBinary')

    $binDir = Join-Path $sandbox 'companion-bin'
    Assert-Equal (Resolve-CompanionInstallDir $binDir) $binDir 'Resolve-CompanionInstallDir honors explicit -InstallDir'

    $srcFile = Join-Path $sandbox 'src-atp.exe'
    $dstFile = Join-Path $binDir 'anything-to-prompt.exe'
    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    $staleOld = Join-Path $binDir 'anything-to-prompt.exe.old.99999'
    [System.IO.File]::WriteAllText($srcFile, 'binary-v1', [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText($staleOld, 'stale', [System.Text.UTF8Encoding]::new($false))

    Copy-CompanionBinary -SourcePath $srcFile -DestPath $dstFile
    Assert-True (Test-Path $dstFile) 'copies binary to destination'
    Assert-Equal ([System.IO.File]::ReadAllText($dstFile)) 'binary-v1' 'copied payload matches source'
    Assert-True (-not (Test-Path $staleOld)) 'cleans up stale .old.* file'

    # Idempotent self-copy (Source == Dest) does not throw
    Copy-CompanionBinary -SourcePath $dstFile -DestPath $dstFile
    Assert-Equal ([System.IO.File]::ReadAllText($dstFile)) 'binary-v1' 'self-copy is idempotent no-op'
  }
} finally {
  if (Test-Path $sandbox) {
    Remove-Item -Recurse -Force $sandbox -ErrorAction SilentlyContinue
  }
}

Write-Host "`nSummary: passed=$($script:passed), failed=$($script:failed)"
if ($script:failed -gt 0) {
  exit 1
}
exit 0
