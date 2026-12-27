#requires -Version 7.2
<#
.SYNOPSIS
    Exercise a two-block diff3 merge in a newly created Windows QA checkout.
.DESCRIPTION
    Requires an interactive desktop. Uses only the new client's own window
    queue and captures its client area. Does not use the clipboard, global
    keystrokes, or a developer's repository or application profile.
#>
[CmdletBinding()]
param(
    [switch]$CheckOnly,
    [switch]$FixtureOnly,
    [ValidateRange(300, 5000)][int]$Delay = 650
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'smoke-ui.ps1') -CheckOnly | Out-Null

if (-not ('GitikConflictKeys' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class GitikConflictKeys {
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint sender, uint receiver, bool attach);
    [DllImport("user32.dll")] static extern bool GetKeyboardState(byte[] keys);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] keys);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint key, uint mode);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    static uint Owner(IntPtr window, uint expected) {
        uint actual;
        uint thread = GetWindowThreadProcessId(window, out actual);
        if (thread == 0 || actual != expected) throw new InvalidOperationException("Lost the QA window.");
        return thread;
    }
    static void Send(IntPtr window, uint pid, uint key, bool up) {
        uint data = 1u | (MapVirtualKey(key, 0) << 16) | (up ? 0xc0000000u : 0u)
            | (key == 40 ? 0x01000000u : 0u) | (key == 18 && !up ? 0u : 0x20000000u);
        Owner(window, pid);
        if (!PostMessage(window, up ? 0x105u : 0x104u, (IntPtr)key, (IntPtr)data))
            throw new InvalidOperationException("Could not post a QA Alt shortcut.");
    }
    public static void Alt(IntPtr window, uint pid, uint key) {
        uint self = GetCurrentThreadId(), target = Owner(window, pid);
        if (!AttachThreadInput(self, target, true)) throw new InvalidOperationException("Cannot share the QA input queue.");
        var saved = new byte[256];
        try {
            if (!GetKeyboardState(saved)) throw new InvalidOperationException("Cannot read the QA keyboard state.");
            var state = new byte[256];
            state[18] = state[164] = 128;
            if (!SetKeyboardState(state)) throw new InvalidOperationException("Cannot prepare Alt.");
            Send(window, pid, 18, false);
            Send(window, pid, key, false);
            Send(window, pid, key, true);
            System.Threading.Thread.Sleep(180);
            SetKeyboardState(saved);
            Send(window, pid, 18, true);
        } finally {
            SetKeyboardState(saved);
            AttachThreadInput(self, target, false);
        }
    }
}
'@
}
if ($CheckOnly) { Write-Output 'Compiled the window-scoped QA helpers.'; return }

$root = Split-Path -Parent $PSScriptRoot
$qa = Join-Path $root 'target\qa'
foreach ($dir in @((Join-Path $root 'target'), $qa)) {
    if (-not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Path $dir) }
    if ((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Unexpected QA directory redirection at $dir"
    }
}
$out = (New-Item -ItemType Directory -Path (Join-Path $qa "conflict-$([guid]::NewGuid().ToString('N'))")).FullName
Write-Output $out
$repo = (New-Item -ItemType Directory -Path (Join-Path $out 'sync-engine')).FullName
$private = (New-Item -ItemType Directory -Path (Join-Path $out 'home')).FullName
$empty = (New-Item -ItemType Directory -Path (Join-Path $out 'empty-template')).FullName
$profileDir = (New-Item -ItemType Directory -Path (Join-Path $out 'profile')).FullName
$git = (Get-Command git.exe -CommandType Application | Select-Object -First 1).Source
$settings = Join-Path $repo 'settings.ini'
$utf8 = [Text.UTF8Encoding]::new($false)

function New-ConflictProcess([string]$Program, [string]$Directory) {
    $start = [Diagnostics.ProcessStartInfo]::new($Program)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $Directory
    $start.RedirectStandardError = $true
    foreach ($key in @($start.Environment.Keys)) {
        if ($key -like 'GIT_*') { [void]$start.Environment.Remove($key) }
    }
    foreach ($key in @('HOME','USERPROFILE','XDG_CONFIG_HOME')) { $start.Environment[$key] = $private }
    $start.Environment['GIT_CONFIG_GLOBAL'] = Join-Path $private 'empty-config'
    $start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
    $start.Environment['GIT_ATTR_NOSYSTEM'] = '1'
    $start.Environment['GIT_CEILING_DIRECTORIES'] = $out
    $start.Environment['GIT_TERMINAL_PROMPT'] = '0'
    $start.Environment['GIT_ALLOW_PROTOCOL'] = ''
    $start.Environment['GIT_NO_LAZY_FETCH'] = '1'
    return $start
}

function Invoke-ConflictGit([string[]]$Arguments, [int]$Expected = 0) {
    $start = New-ConflictProcess $git $repo
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    foreach ($arg in @('--no-pager','--no-optional-locks','--no-lazy-fetch',
        '-c',"core.hooksPath=$empty",'-c','user.name=Alex Kim','-c','user.email=alex@example.invalid',
        '-c','maintenance.auto=false') + $Arguments) { $start.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $errors = $process.StandardError.ReadToEndAsync()
        $stdout = $process.StandardOutput.ReadToEnd()
        $process.WaitForExit()
        if ($process.ExitCode -ne $Expected) { throw "Fixture Git $Arguments failed. $($errors.Result)" }
        return $stdout.TrimEnd("`r", "`n")
    } finally { $process.Dispose() }
}

function New-ConflictText([int]$Seconds, [string]$Level) {
    return @(
        '[sync]', "timeout_seconds = $Seconds", 'retry_count = 3', 'retry_delay = 2', '',
        '[queue]', 'capacity = 500', 'workers = 4', 'batch_size = 50', '',
        '[logging]', "level = $Level", 'timestamps = true', ''
    ) -join "`n"
}

function Get-ConflictState([string]$Phase) {
    $state = [ordered]@{
        head = Invoke-ConflictGit @('rev-parse','HEAD')
        merge = Invoke-ConflictGit @('rev-parse','MERGE_HEAD')
        refs = Invoke-ConflictGit @('for-each-ref','--format=%(refname) %(objectname)')
        entries = Invoke-ConflictGit @('ls-files','--stage')
        status = Invoke-ConflictGit @('status','--porcelain=v1')
        index_sha256 = (Get-FileHash -LiteralPath (Join-Path $repo '.git\index')).Hash
        worktree_sha256 = (Get-FileHash -LiteralPath $settings).Hash
        worktree_oid = Invoke-ConflictGit @('hash-object','--no-filters','--','settings.ini')
    }
    $state | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $out "$Phase.json") -Encoding utf8
    if ($Phase -ne 'before' -and ($state.head -cne $before.head -or $state.merge -cne $before.merge -or
        $state.refs -cne $before.refs)) { throw "Unexpected HEAD, MERGE_HEAD or refs at $Phase" }
    return $state
}

[void](Invoke-ConflictGit @('init','--quiet','--initial-branch=main',"--template=$empty"))
if ((Invoke-ConflictGit @('rev-parse','--show-toplevel')).Replace('/', '\') -ne $repo) { throw 'Wrong QA checkout' }
[void](Invoke-ConflictGit @('config','--local','core.autocrlf','false'))
[void](Invoke-ConflictGit @('config','--local','merge.conflictStyle','diff3'))
[IO.File]::WriteAllText($settings, (New-ConflictText 15 'warn'), $utf8)
[void](Invoke-ConflictGit @('add','--','settings.ini'))
[void](Invoke-ConflictGit @('commit','-qm','Configure the sync worker'))
[void](Invoke-ConflictGit @('switch','-qc','feature/retries'))
[IO.File]::WriteAllText($settings, (New-ConflictText 45 'debug'), $utf8)
[void](Invoke-ConflictGit @('commit','-qam','Trace retries on slow connections'))
[void](Invoke-ConflictGit @('switch','-q','main'))
[IO.File]::WriteAllText($settings, (New-ConflictText 25 'info'), $utf8)
[void](Invoke-ConflictGit @('commit','-qam','Set the default sync timeout'))
[void](Invoke-ConflictGit @('merge','--no-edit','--no-commit','feature/retries') 1)
$before = Get-ConflictState 'before'
$original = [IO.File]::ReadAllText($settings)
$expected = New-ConflictText 25 'debug'
if ($before.status -ne 'UU settings.ini' -or ($before.entries -split "`n").Count -ne 3 -or
    [regex]::Matches($original,'(?m)^<<<<<<< ').Count -ne 2 -or
    [regex]::Matches($original,'(?m)^\|{7} ').Count -ne 2) { throw 'Expected two real diff3 conflicts' }
if ($FixtureOnly) { Write-Output 'Verified the isolated merge fixture.'; return }

$binary = Join-Path $out 'gitik.exe'
Copy-Item -LiteralPath (Join-Path $root 'target\release\gitik.exe') -Destination $binary
$start = New-ConflictProcess $binary $out
foreach ($arg in @('--profile', $profileDir, $repo)) { $start.ArgumentList.Add($arg) }
$frames = [Collections.Generic.List[object]]::new()
$keys = [Collections.Generic.List[string]]::new()
$clock = [Diagnostics.Stopwatch]::StartNew()
$passed = $false

function Send-ConflictKey([int]$Key, [ValidateSet('Ctrl','Alt','Shift','None')][string]$Modifier = 'None',
    [int]$Wait = $Delay) {
    if ($app.HasExited) { throw 'The QA process exited' }
    [void][GitikSmoke]::Check($window, $app.Id)
    if ($Modifier -eq 'Alt') {
        [GitikConflictKeys]::Alt($window, $app.Id, $Key)
    } else {
        $vk = @{Ctrl = 17; Shift = 16; None = 0}[$Modifier]
        [GitikSmoke]::Press($window, $app.Id, $Key, $vk)
    }
    $keys.Add("$Modifier+$Key")
    Start-Sleep -Milliseconds $Wait
}

function Save-ConflictFrame([string]$Name, [switch]$WaitForDialog) {
    if ($app.HasExited) { throw "Gitik exited before $Name" }
    [void][GitikSmoke]::Check($window, $app.Id)
    $previous = [GitikSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    if ($previous -eq [IntPtr]::Zero) { throw 'Cannot use native window dimensions' }
    try {
        $rect = [GitikSmoke+Rect]::new()
        if (-not [GitikSmoke]::GetClientRect($window, [ref]$rect)) { throw 'Cannot measure the QA window' }
        $image = [Drawing.Bitmap]::new($rect.right, $rect.bottom, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
        try {
            $deadline = $clock.ElapsedMilliseconds + 30000
            do {
                $g = [Drawing.Graphics]::FromImage($image)
                try {
                    $dc = $g.GetHdc()
                    try {
                        [void][GitikSmoke]::Check($window, $app.Id)
                        if (-not [GitikSmoke]::PrintWindow($window, $dc, 3)) { throw 'Cannot capture the QA window' }
                    } finally { $g.ReleaseHdc($dc) }
                } finally { $g.Dispose() }
                $luma = $image.GetPixel(3, 3).GetBrightness()
                $pending = $WaitForDialog -and $luma -gt 0.75 * $frames[2].corner_luma
                if ($pending) { Start-Sleep -Milliseconds 220 }
            } while ($pending -and $clock.ElapsedMilliseconds -lt $deadline)
            [void][GitikSmoke]::Check($window, $app.Id)
            $png = Join-Path $out "$Name.png"
            $image.Save($png, [Drawing.Imaging.ImageFormat]::Png)
            $frames.Add([ordered]@{ name = $Name; corner_luma = $luma; ms = $clock.ElapsedMilliseconds
                sha256 = (Get-FileHash -LiteralPath $png).Hash })
            Write-Output $png
            if ($pending -or $luma -eq 0) { throw "Missing expected Gitik view at $Name" }
        } finally { $image.Dispose() }
    } finally { [void][GitikSmoke]::SetThreadDpiAwarenessContext($previous) }
}

$app = [Diagnostics.Process]::Start($start)
$stderr = $app.StandardError.ReadToEndAsync()
try {
    do {
        Start-Sleep -Milliseconds 100
        $app.Refresh()
        if ($app.HasExited -or $clock.Elapsed.TotalSeconds -gt 40) { throw 'QA window unavailable' }
        $window = $app.MainWindowHandle
    } until ($window -ne [IntPtr]::Zero)
    [void][GitikSmoke]::Check($window, $app.Id)
    if (-not [GitikSmoke]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, 1650, 1010, 22)) {
        throw 'Cannot resize the QA window'
    }
    Start-Sleep -Seconds 3
    Save-ConflictFrame '00-trust'
    Send-ConflictKey 13 Ctrl 5500
    Save-ConflictFrame '01-graph'
    Send-ConflictKey 87
    Save-ConflictFrame '02-working'
    Send-ConflictKey 13 None 1500
    Save-ConflictFrame '03-editor' -WaitForDialog
    Send-ConflictKey 40 Alt
    Save-ConflictFrame '04-second'
    Send-ConflictKey 50 Alt
    Save-ConflictFrame '05-remaining'
    Send-ConflictKey 49 Alt
    Save-ConflictFrame '06-edited'
    $edited = Get-ConflictState 'edited'
    if ($edited.entries -cne $before.entries -or $edited.worktree_sha256 -ne $before.worktree_sha256) {
        throw 'Editor changed the index or file before Save'
    }
    Send-ConflictKey 13 Ctrl 2000
    Save-ConflictFrame '07-save-preview' -WaitForDialog
    Send-ConflictKey 13 Ctrl
    $deadline = $clock.ElapsedMilliseconds + 30000
    while ([IO.File]::ReadAllText($settings) -ceq $original -and $clock.ElapsedMilliseconds -lt $deadline) {
        Start-Sleep -Milliseconds 300
    }
    Start-Sleep -Seconds 3
    Save-ConflictFrame '08-saved'
    $saved = Get-ConflictState 'saved'
    if ([IO.File]::ReadAllText($settings) -cne $expected -or $saved.entries -cne $before.entries -or
        $saved.status -ne 'UU settings.ini') { throw 'Save did not preserve all three stages and the exact edited text' }
    Send-ConflictKey 87
    Send-ConflictKey 121 Shift
    # File actions, first row Copy path, thirteenth row Use working file.
    foreach ($i in 1..12) { Send-ConflictKey 40 None 100 }
    Start-Sleep -Milliseconds $Delay
    Save-ConflictFrame '09-use-working-file' -WaitForDialog
    Send-ConflictKey 13 None 2000
    Save-ConflictFrame '10-resolve-preview' -WaitForDialog
    Send-ConflictKey 13 Ctrl
    $deadline = $clock.ElapsedMilliseconds + 30000
    while ((Invoke-ConflictGit @('ls-files','--unmerged')) -and $clock.ElapsedMilliseconds -lt $deadline) {
        Start-Sleep -Milliseconds 450
    }
    Start-Sleep -Seconds 3
    Save-ConflictFrame '11-resolved'
    $resolved = Get-ConflictState 'resolved'
    if ($resolved.entries -cne "100644 $($saved.worktree_oid) 0`tsettings.ini" -or
        $resolved.worktree_sha256 -ne $saved.worktree_sha256 -or $resolved.status -ne 'M  settings.ini') {
        throw 'Expected the exact saved blob at stage 0, with the merge still pending'
    }
    $passed = $true
    Write-Output 'Verified editor, save and mark-resolved transitions without committing.'
} finally {
    if (-not $app.HasExited) {
        [void]$app.CloseMainWindow()
        [void]$app.WaitForExit(5000)
    }
    if ($stderr.Wait(1000)) { Set-Content -LiteralPath (Join-Path $out 'stderr.log') -Value $stderr.Result }
    [ordered]@{ build = (Get-FileHash -LiteralPath $binary).Hash; pid = $app.Id; process_exited = $app.HasExited
        exit_code = if ($app.HasExited) { $app.ExitCode } else { $null }
        verified = $passed; keys = $keys; frames = $frames } | ConvertTo-Json -Depth 5 |
        Set-Content -LiteralPath (Join-Path $out 'capture.json') -Encoding utf8
    $app.Dispose()
}
