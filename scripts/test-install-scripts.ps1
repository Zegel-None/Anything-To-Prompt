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
  Invoke-Test 'AST parse succeeds with 0 syntax errors in pwsh and Windows PowerShell 5.1 for all scripts/*.ps1' {
    $ps1Files = @(Get-ChildItem -Path $PSScriptRoot -Filter '*.ps1' -File)
    Assert-True ($ps1Files.Count -ge 4) 'Found scripts/*.ps1'
    foreach ($f in $ps1Files) {
      $parsed = Parse-ScriptAst $f.FullName
      Assert-Equal $parsed.Errors.Count 0 "Zero pwsh AST errors for $($f.Name)"
      $raw = Get-Content -Raw -Encoding UTF8 $f.FullName
      Assert-True ($raw -notmatch '[^\x00-\x7F]') "Pure ASCII content in $($f.Name)"
    }
    if (Get-Command powershell.exe -ErrorAction SilentlyContinue) {
      $ps51Script = Join-Path $sandbox 'check-ps51-ast.ps1'
      $ps51Check = @'
param([string]$Dir)
$files = Get-ChildItem -Path $Dir -Filter '*.ps1' -File
foreach ($f in $files) {
  $tokens = $null
  $errors = $null
  $null = [System.Management.Automation.Language.Parser]::ParseFile($f.FullName, [ref]$tokens, [ref]$errors)
  if ($errors -and $errors.Count -gt 0) {
    Write-Error ("PS 5.1 AST parse error in " + $f.Name + ": " + ($errors[0].Message))
    exit 1
  }
}
exit 0
'@
      [System.IO.File]::WriteAllText($ps51Script, $ps51Check, [System.Text.UTF8Encoding]::new($false))
      $out = & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $ps51Script -Dir $PSScriptRoot 2>&1 | Out-String
      Assert-Equal $LASTEXITCODE 0 "Windows PowerShell 5.1 AST check failed: $out"
    }
  }

  Invoke-Test 'install-office-mcp.ps1 exposes expected parameters and Test-CommandExists works' {
    $parsed = Parse-ScriptAst $officeScript
    $paramNames = @($parsed.Ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
    foreach ($expected in @('Suite', 'InstallDir', 'DshBundleDir', 'ConfigureDsh', 'SkipSkills')) {
      Assert-True ($paramNames -contains $expected) "install-office-mcp.ps1 param -$expected"
    }

    $fnDef = Import-AstFunction $parsed.Ast 'Test-CommandExists'
    . $fnDef
    Assert-True (Test-CommandExists 'pwsh') 'pwsh command exists'
    Assert-True (-not (Test-CommandExists 'definitely-nonexistent-atp-cmd-9f8e7d')) 'bogus command returns false'
  }

  Invoke-Test 'install-office-mcp.ps1 stages standalone DSH bundle without touching ~/.dsh/profiles/web' {
    $rawOffice = Get-Content -Raw -Encoding UTF8 $officeScript
    Assert-True ($rawOffice -notmatch 'profiles\\web\\cordis\.patch\.yml') 'no direct ~/.dsh/profiles/web/cordis.patch.yml writes'
    Assert-True ($rawOffice -notmatch 'weknora') 'no stale weknora references'

    $parsed = Parse-ScriptAst $officeScript
    . (Import-AstFunction $parsed.Ast 'Write-Utf8NoBom')
    . (Import-AstFunction $parsed.Ast 'Stage-DshOfficeBundle')

    $bundleDir = Join-Path $sandbox 'office-bundle'
    $servers = @(
      [pscustomobject]@{
        Id         = 'mcp-excel-live'
        ServerName = 'excel-live'
        Command    = 'cmd.exe'
        Args       = @('/c', "C:\O'Brien\excel-mcp-server.cmd")
        Cwd        = 'C:\work\excel'
        Repo       = 'negokaz/excel-mcp-server (MIT)'
      }
    )
    $staged = Stage-DshOfficeBundle -BundleDir $bundleDir -Servers $servers
    Assert-Equal $staged $bundleDir 'returns staged bundle directory'
    $pkgFile = Join-Path $bundleDir 'package.json'
    $patchFile = Join-Path $bundleDir 'cordis.patch.yml'
    Assert-True (Test-Path $pkgFile) 'creates standalone package.json'
    Assert-True (Test-Path $patchFile) 'creates standalone cordis.patch.yml'
    $patchText = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Match $patchText 'id:\s*mcp-excel-live' 'contains mcp-excel-live entry'
    Assert-Match $patchText "O''Brien" 'escapes single quote in YAML arg'
    $patchBytes = [System.IO.File]::ReadAllBytes($patchFile)
    $hasBom = ($patchBytes.Length -ge 3 -and $patchBytes[0] -eq 0xEF -and $patchBytes[1] -eq 0xBB -and $patchBytes[2] -eq 0xBF)
    Assert-True (-not $hasBom) 'standalone cordis.patch.yml written without BOM'
  }

  Invoke-Test 'install-solidworks-mcp.ps1 exposes expected parameters and helpers' {
    $parsed = Parse-ScriptAst $swScript
    $paramNames = @($parsed.Ast.ParamBlock.Parameters | ForEach-Object { $_.Name.VariablePath.UserPath })
    foreach ($expected in @('RepoPath', 'InstallDir', 'PythonPath', 'DshBundleDir', 'ConfigureDsh', 'ForceUpdate', 'ConfigureExternalClients')) {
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

  Invoke-Test 'Stage-DshSolidWorksBundle creates standalone bundle, escapes quotes, and force-updates idempotently without .bak clutter' {
    $rawSw = Get-Content -Raw -Encoding UTF8 $swScript
    Assert-True ($rawSw -notmatch 'D:\\Agent-Studio') 'no hardcoded personal D:\Agent-Studio path'
    Assert-True ($rawSw -notmatch 'profiles\\web\\cordis\.patch\.yml') 'no direct ~/.dsh/profiles/web/cordis.patch.yml writes'
    Assert-True ($rawSw -notmatch 'weknora') 'no stale weknora references'

    $parsed = Parse-ScriptAst $swScript
    . (Import-AstFunction $parsed.Ast 'Write-Utf8NoBom')
    . (Import-AstFunction $parsed.Ast 'Upsert-DshSolidWorksPatch')
    . (Import-AstFunction $parsed.Ast 'Stage-DshSolidWorksBundle')

    $bundleDir = Join-Path $sandbox 'sw-bundle'
    $py1 = Join-Path $sandbox "O'Brien\python.exe"
    $srv1 = Join-Path $sandbox 'repo1\mcp-server\server.py'
    $cwd1 = Join-Path $sandbox 'repo1'

    $staged = Stage-DshSolidWorksBundle -BundleDir $bundleDir -PythonExe $py1 -ServerScript $srv1 -RepoRoot $cwd1 -ReplaceExisting $false
    Assert-Equal $staged $bundleDir 'returns staged SolidWorks bundle dir'
    $patchFile = Join-Path $bundleDir 'cordis.patch.yml'
    Assert-True (Test-Path (Join-Path $bundleDir 'package.json')) 'creates standalone package.json'
    Assert-True (Test-Path $patchFile) 'creates standalone cordis.patch.yml'

    $after1 = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Equal ([regex]::Matches($after1, '(?m)^\s*-\s*id:\s*mcp-solidworks\b').Count) 1 'exactly one mcp-solidworks block'
    Assert-Match $after1 "O''Brien" 'escapes single quote in YAML command path'

    $py2 = Join-Path $sandbox 'env2\python.exe'
    $srv2 = Join-Path $sandbox 'repo2\mcp-server\server.py'
    $cwd2 = Join-Path $sandbox 'repo2'
    $null = Stage-DshSolidWorksBundle -BundleDir $bundleDir -PythonExe $py2 -ServerScript $srv2 -RepoRoot $cwd2 -ReplaceExisting $false
    $after2 = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Match $after2 "O''Brien" 'keeps existing path when ReplaceExisting is false'

    $null = Stage-DshSolidWorksBundle -BundleDir $bundleDir -PythonExe $py2 -ServerScript $srv2 -RepoRoot $cwd2 -ReplaceExisting $true
    $after3 = Get-Content -Raw -Encoding UTF8 $patchFile
    Assert-Equal ([regex]::Matches($after3, '(?m)^\s*-\s*id:\s*mcp-solidworks\b').Count) 1 'still one mcp-solidworks block after ForceUpdate'
    Assert-Match $after3 ([regex]::Escape($py2)) 'updates python path on ForceUpdate'
    Assert-True ($after3 -notmatch "O''Brien") 'removes old python path on ForceUpdate'

    $baks = @(Get-ChildItem -Path $bundleDir -Filter '*.bak*')
    Assert-Equal $baks.Count 0 'writes no .bak clutter files'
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
