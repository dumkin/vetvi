#requires -Version 7.2
<#
.SYNOPSIS
    Package an existing release, test install and removal, then capture keyboard previews.
#>
param(
    [string]$Candidate = 'dist/windows-local',
    [string]$Run = 'target/qa/windows-local',
    [string]$CaptureRun,
    [string]$ConflictRun,
    [string]$ReviewRun,
    [string]$SessionRun,
    [switch]$UseExistingCandidate,
    [ValidateRange(200, 10000)][int]$Delay = 1000
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($PWD.Path -ne $root) { throw 'Start in the Gitik workspace root' }
if (Test-Path -LiteralPath $Run) { throw 'Choose a fresh -Run directory to retain prior evidence' }
$originalPath = $env:PATH
try {
    if (-not $UseExistingCandidate) {
        if (Test-Path -LiteralPath 'target/qa/innosetup-portable/ISCC.exe') {
            $compiler = & "$PSScriptRoot\prepare-inno.ps1" -VerifyOnly
            $env:PATH = "$compiler;$originalPath"
        }
        if (-not (Get-Command ISCC.exe -ErrorAction SilentlyContinue)) {
            throw 'Run scripts/prepare-inno.ps1 before creating Windows packages'
        }
        python -B scripts/package.py --output $Candidate
        if ($LASTEXITCODE -ne 0) { throw 'Packaging failed' }
    }
    $manifest = Get-Content -LiteralPath "$Candidate\manifest.json" -Raw | ConvertFrom-Json
    $exe = Join-Path $root 'target\release\gitik.exe'
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $manifest.source_binary_sha256) {
        throw 'Rebuild the package from this exact executable'
    }
    $results = @(python -B scripts/install_windows.py $Candidate)
    if ($LASTEXITCODE -ne 0) { throw 'Installer check failed' }
    $install = $results[-1]
    Write-Output $install
    if (-not $CaptureRun) {
        $CaptureRun = "$Run\ui"
        & "$PSScriptRoot\smoke-ui.ps1" -Binary $exe -Output $CaptureRun -Theme dark -Extended -Delay $Delay
    }
    if (-not $ConflictRun) {
        $outputs = @(& "$PSScriptRoot\conflict-ui.ps1")
        $ConflictRun = $outputs[0]
    }
    Write-Output $ConflictRun
    $extra = @()
    if ($ReviewRun) { $extra += @('--review', $ReviewRun) }
    if ($SessionRun) { $extra += @('--session', $SessionRun) }
    python -B scripts/acceptance.py windows "$Run\acceptance" --candidate $Candidate --ui $CaptureRun --install $install --conflict $ConflictRun @extra
    if ($LASTEXITCODE -ne 0) { throw 'Evidence validation failed' }
} finally {
    $env:PATH = $originalPath
}
