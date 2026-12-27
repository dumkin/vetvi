#requires -Version 7.2
# Acquire the pinned portable compiler in the workspace. Never change the user PATH.
[CmdletBinding()]
param([switch]$VerifyOnly)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [IntPtr]::Size -ne 8) { throw 'Windows x64 required' }
$root = Split-Path -Parent $PSScriptRoot
$tools = Join-Path $root 'target\qa'
$dir = Join-Path $tools 'innosetup-portable'
$compiler = Join-Path $dir 'ISCC.exe'
$installer = Join-Path $tools 'innosetup-7.1.1-x64.exe'
$url = 'https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe'
$expected = '8A5A6711C3766A6E5FB74F280BA0E3551E719CE94538D901FDBD1F8F9920B3F0'

function Assert-InnoPublisher([string]$File) {
    $signature = Get-AuthenticodeSignature -LiteralPath $File
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notlike 'CN=Pyrsys B.V.,*') {
        throw 'The expected Inno Setup publisher signature is missing or invalid'
    }
}

if (-not $VerifyOnly) {
    if (Test-Path -LiteralPath $dir) { throw 'Portable compiler directory exists. Use -VerifyOnly.' }
    [void][IO.Directory]::CreateDirectory($tools)
    if (-not (Test-Path -LiteralPath $installer)) {
        Invoke-WebRequest -Uri $url -OutFile $installer
    }
}
if ((Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash -ne $expected) {
    throw 'Unexpected Inno Setup installer digest'
}
Assert-InnoPublisher $installer
if (-not $VerifyOnly) {
    $options = @('/PORTABLE=1', '/CURRENTUSER', '/VERYSILENT', '/NORESTART', '/NOICONS',
                 '/SUPPRESSMSGBOXES', '/NOCLOSEAPPLICATIONS', ('/DIR="' + $dir + '"'))
    $process = Start-Process -FilePath $installer -ArgumentList $options -PassThru -Wait -WindowStyle Hidden
    if ($process.ExitCode -ne 0) { throw "Portable compiler extraction failed ($($process.ExitCode))" }
}
Assert-InnoPublisher $compiler
if ((& $compiler --version) -ne '7.1.1') { throw 'Unexpected Inno Setup compiler version' }
Write-Output $dir
