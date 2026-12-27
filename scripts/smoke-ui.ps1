#requires -Version 7.2
<#
.SYNOPSIS
    Capture the Windows Gitik demo in an interactive, otherwise idle QA session.
.DESCRIPTION
    Launches a new process with a private profile, verifies its main window and
    process ownership before every shortcut and captures that window only.
    Never takes a desktop screenshot. Inspect the PNGs before recording results.
#>
[CmdletBinding()]
param(
    [string]$Binary = "$PSScriptRoot\..\target\release\gitik.exe",
    [string]$Output = "$PSScriptRoot\..\target\qa\ui-$([DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff'))",
    [ValidateRange(960, 4096)][int]$Width = 1720,
    [ValidateRange(600, 2160)][int]$Height = 1000,
    [ValidateRange(200, 10000)][int]$Delay = 800,
    [ValidateRange(1000, 60000)][int]$OpenDelay = 4500,
    [ValidateSet('auto','dark','light')][string]$Theme = 'auto',
    [switch]$Extended,
    [switch]$Workspace,
    # Writes only in the new, isolated recovery fixture. Does not open the demo.
    [switch]$Recovery,
    [switch]$CheckOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [IntPtr]::Size -ne 8) { throw 'Windows x64 required' }
Add-Type -AssemblyName System.Drawing.Common
. "$PSScriptRoot/ui-ready.ps1"
if (-not ('GitikSmoke' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class GitikSmoke {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int left, top, right, bottom; }
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr insertAfter,
        int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint key, uint mode);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint sender, uint receiver, bool attach);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] keys);

    public static uint Check(IntPtr hwnd, uint expected) {
        uint pid;
        uint target = GetWindowThreadProcessId(hwnd, out pid);
        if (hwnd == IntPtr.Zero || target == 0 || pid != expected || !IsWindowVisible(hwnd))
            throw new InvalidOperationException("The new Gitik window is unavailable.");
        return target;
    }
    static void Key(IntPtr hwnd, uint pid, ushort code, bool up) {
        uint info = 1u | (MapVirtualKey(code, 0) << 16) | (up ? 0xc0000000u : 0u)
            | (code == 0x28 ? 0x01000000u : 0u);
        Check(hwnd, pid);
        if (!PostMessage(hwnd, up ? 0x101u : 0x100u, (IntPtr)code, (IntPtr)info))
            throw new InvalidOperationException("Unable to post a Gitik key event.");
    }
    public static void Filter(IntPtr hwnd, uint pid, string text) {
        // WM_CHAR goes to the focused filter inside this window. It does
        // not depend on the installed keyboard layout or the menu order.
        foreach (char c in text) {
            Check(hwnd, pid);
            if (!PostMessage(hwnd, 0x102u, (IntPtr)c, (IntPtr)1))
                throw new InvalidOperationException("Cannot filter Gitik actions.");
        }
    }
    public static void Press(IntPtr hwnd, uint pid, ushort code, ushort modifier) {
        // GPUI reads GetKeyState on its own event queue. Share only the new
        // Gitik window's queue for a modifier, never dispatch global input.
        uint sender = GetCurrentThreadId(), target = Check(hwnd, pid);
        if (modifier != 0 && !AttachThreadInput(sender, target, true))
            throw new InvalidOperationException("Cannot reach the Gitik keyboard queue.");
        try {
            if (modifier != 0) {
                var keys = new byte[256];
                keys[modifier] = keys[modifier == 17 ? 162 : 160] = 0x80;
                if (!SetKeyboardState(keys)) throw new InvalidOperationException("Cannot prepare modifier.");
                Key(hwnd, pid, modifier, false);
            }
            Key(hwnd, pid, code, false);
            Key(hwnd, pid, code, true);
            if (modifier != 0) {
                System.Threading.Thread.Sleep(180);
                SetKeyboardState(new byte[256]);
                Key(hwnd, pid, modifier, true);
            }
        } finally {
            if (modifier != 0) AttachThreadInput(sender, target, false);
        }
    }
}
'@
}
if ($CheckOnly) { Write-Output 'Windows capture helper compiled. No application launched.'; return }

$root = Split-Path -Parent $PSScriptRoot
$repo = Join-Path $root 'target\fixtures\demo'
$manifest = Get-Content -LiteralPath "$repo.json" -Raw | ConvertFrom-Json
if ($manifest.preset -ne 'demo' -or (Get-Item -LiteralPath $repo).LinkType -or
    (Get-Item -LiteralPath "$repo\.git" -Force).LinkType -or
    (Get-Content -LiteralPath "$repo\.git\HEAD" -Raw).Trim() -ne 'ref: refs/heads/feat/review') {
    throw 'Generate a fresh target/fixtures/demo with scripts/fixtures.py first.'
}
$exe = (Get-Item -LiteralPath $Binary).FullName
if ((Split-Path -Leaf $exe) -ne 'gitik.exe') { throw 'Expected a Gitik executable' }
$out = (New-Item -ItemType Directory -Path $Output).FullName
$profileDir = Join-Path $out 'profile'
$isolated = (New-Item -ItemType Directory -Path (Join-Path $out 'home')).FullName
$helper = Join-Path $PSScriptRoot 'ui_fixture.py'
python -B $helper before $out --theme $Theme.ToLowerInvariant()
if ($LASTEXITCODE -ne 0) { throw 'The demo fixture or test profile failed validation' }
if ($Recovery) {
    $repo = Join-Path $out 'recovery'
    python -B $helper recovery $out
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the private recovery fixture' }
}
$start = [Diagnostics.ProcessStartInfo]::new($exe)
$start.UseShellExecute = $false
$start.RedirectStandardError = $true
$start.WorkingDirectory = $out
foreach ($arg in @('--profile', $profileDir, $repo)) { $start.ArgumentList.Add($arg) }
foreach ($key in @($start.Environment.Keys)) {
    if ($key -like 'GIT_*') { [void]$start.Environment.Remove($key) }
}
foreach ($key in @('HOME','USERPROFILE','XDG_CONFIG_HOME')) { $start.Environment[$key] = $isolated }
$start.Environment['GIT_CONFIG_GLOBAL'] = Join-Path $isolated 'no-config'
$start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
$start.Environment['GIT_ATTR_NOSYSTEM'] = '1'
$start.Environment['GIT_ALLOW_PROTOCOL'] = 'file'
$start.Environment['GIT_TERMINAL_PROMPT'] = '0'
$start.Environment['GIT_NO_LAZY_FETCH'] = '1'
$start.Environment['RUST_BACKTRACE'] = '1'
$events = [Collections.Generic.List[object]]::new()
$watch = [Diagnostics.Stopwatch]::StartNew()

function Invoke-GitikKey([ushort]$Code, [switch]$Ctrl, [switch]$Shift) {
    if ($app.HasExited) { throw 'Gitik exited before completing the keyboard route' }
    $modifier = if ($Ctrl) { 17 } elseif ($Shift) { 16 } else { 0 }
    [GitikSmoke]::Press($window, $app.Id, $Code, $modifier)
    Start-Sleep -Milliseconds $Delay
}

function Save-GitikFrame([string]$Name) {
    if ($app.HasExited) { throw "Gitik exited before $Name. Inspect $out\stderr.log." }
    [void][GitikSmoke]::Check($window, $app.Id)
    # PrintWindow paints device pixels. Read the same units, even from a
    # DPI-virtualized PowerShell host. Restore this thread before returning.
    $previous = [GitikSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    if ($previous -eq [IntPtr]::Zero) { throw 'Unable to access physical pixels' }
    try {
        Write-GitikClientArea $Name
    } finally { [void][GitikSmoke]::SetThreadDpiAwarenessContext($previous) }
}

function Write-GitikClientArea([string]$Name) {
    $rect = [GitikSmoke+Rect]::new()
    if (-not [GitikSmoke]::GetClientRect($window, [ref]$rect)) { throw 'Cannot measure Gitik window' }
    $image = [Drawing.Bitmap]::new($rect.right, $rect.bottom, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
    try {
        $deadline = $watch.ElapsedMilliseconds + $(if ($Recovery) { 60000 } else { 25000 })
        do {
            $graphics = [Drawing.Graphics]::FromImage($image)
            try {
                $dc = $graphics.GetHdc()
                try {
                    [void][GitikSmoke]::Check($window, $app.Id)
                    if (-not [GitikSmoke]::PrintWindow($window, $dc, 3)) { throw 'PrintWindow failed' }
                } finally { $graphics.ReleaseHdc($dc) }
            } finally { $graphics.Dispose() }
            # The modal backdrop dims the tab strip. Wait for it before
            # pressing Escape so a slow Git plan cannot open on the next view.
            $luma = $image.GetPixel(3, 3).GetBrightness()
            $pending = $Name -in @('05b-stage-preview','undone-preview','redone-preview') -and $luma -gt 0.75 * $events[-1].corner_luma
            if ($Name -eq '01-graph' -and $Theme -eq 'dark') {
                $pending = !(Test-GitikDemoFrame $image graph)
            } elseif ($Name -in @('04-diff','05a-unstaged') -and $Theme -eq 'dark' -and $Width -ge 1300) {
                $pending = (Test-GitikDemoFrame $image graph) -or !(Test-GitikDemoFrame $image patch)
            }
            if ($pending) { Start-Sleep -Milliseconds 250 }
        } while ($pending -and $watch.ElapsedMilliseconds -lt $deadline)
        [void][GitikSmoke]::Check($window, $app.Id)
        $png = Join-Path $out "$Name.png"
        $image.Save($png, [Drawing.Imaging.ImageFormat]::Png)
        $colors = [Collections.Generic.HashSet[int]]::new()
        for ($y = 0; $y -lt $image.Height; $y += 9) {
            for ($x = 0; $x -lt $image.Width; $x += 9) {
                [void]$colors.Add($image.GetPixel($x, $y).ToArgb())
            }
        }
        $events.Add([ordered]@{ frame = "$Name.png"; elapsed_ms = $watch.ElapsedMilliseconds
            width = $image.Width; height = $image.Height; sampled_colors = $colors.Count
            dpi = [GitikSmoke]::GetDpiForWindow($window); corner_luma = $luma
            sha256 = (Get-FileHash -LiteralPath $png).Hash })
        Write-Output $png
        if ($colors.Count -lt 6) { throw "Blank or unavailable Gitik client area in $Name" }
        if ($pending) { throw "Timed out waiting for $Name" }
    } finally { $image.Dispose() }
}

$app = [Diagnostics.Process]::Start($start)
$diagnostics = $app.StandardError.ReadToEndAsync()
try {
    do {
        Start-Sleep -Milliseconds 100
        $app.Refresh()
        if ($app.HasExited -or $watch.Elapsed.TotalSeconds -gt 30) { throw 'Gitik failed to open' }
        $window = $app.MainWindowHandle
    } until ($window -ne [IntPtr]::Zero)
    [void][GitikSmoke]::Check($window, $app.Id)
    if (-not [GitikSmoke]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, $Width, $Height, 22)) {
        throw 'Cannot resize Gitik window'
    }
    Start-Sleep -Milliseconds $OpenDelay
    Save-GitikFrame '00-trust'
    Invoke-GitikKey 13 -Ctrl
    Start-Sleep -Milliseconds $OpenDelay
    if ($Recovery) {
        Save-GitikFrame '01-initial'
        Invoke-GitikKey 75 -Ctrl
        [GitikSmoke]::Filter($window, $app.Id, 'Create branch')
        Start-Sleep -Milliseconds $Delay
        Invoke-GitikKey 13
        [GitikSmoke]::Filter($window, $app.Id, 'test/recovery')
        Start-Sleep -Milliseconds $Delay
        Save-GitikFrame '02-input'
        Invoke-GitikKey 13
        foreach ($phase in @('created','undone','redone')) {
            if ($phase -ne 'created') {
                if ($phase -eq 'undone') { Invoke-GitikKey 90 -Ctrl } else { Invoke-GitikKey 89 -Ctrl }
                Start-Sleep -Milliseconds $OpenDelay
                Save-GitikFrame "$phase-preview"
                Invoke-GitikKey 13 -Ctrl
            }
            $expected = if ($phase -eq 'undone') { 'ref: refs/heads/main' } else { 'ref: refs/heads/test/recovery' }
            $timer = [Diagnostics.Stopwatch]::StartNew()
            while ((Get-Content -LiteralPath "$repo\.git\HEAD" -Raw).Trim() -ne $expected) {
                if ($timer.Elapsed.TotalSeconds -gt 90) {
                    Save-GitikFrame "$phase-error"
                    throw "Recovery step failed at $phase"
                }
                Start-Sleep -Milliseconds 250
            }
            Start-Sleep -Milliseconds $OpenDelay
            Save-GitikFrame $phase
            python -B $helper $phase $out
            if ($LASTEXITCODE -ne 0) { throw "Recovery verification failed at $phase" }
        }
        return
    }
    Save-GitikFrame '01-graph'
    if ($Workspace) {
        Invoke-GitikKey 40 -Shift
        Invoke-GitikKey 40 -Shift
        Start-Sleep -Milliseconds $OpenDelay
        Save-GitikFrame '01a-range'
        Invoke-GitikKey 27
        Invoke-GitikKey 72
        foreach ($command in @('Create branch','Pull mode','Activity logs','Settings')) {
            Invoke-GitikKey 75 -Ctrl
            [GitikSmoke]::Filter($window, $app.Id, $command)
            Start-Sleep -Milliseconds $Delay
            Invoke-GitikKey 13
            Save-GitikFrame ('01b-' + $command.Replace(' ', '-'))
            if ($command -eq 'Settings') {
                Invoke-GitikKey 9
                Save-GitikFrame '01c-appearance'
                Invoke-GitikKey 9
                Save-GitikFrame '01d-history'
            }
            Invoke-GitikKey 27
        }
    }
    Invoke-GitikKey 40
    Invoke-GitikKey 40
    Start-Sleep -Milliseconds $OpenDelay
    Save-GitikFrame '02-commit'
    Invoke-GitikKey 13
    Save-GitikFrame '03-files'
    Invoke-GitikKey 13
    Start-Sleep -Milliseconds $OpenDelay
    Save-GitikFrame '04-diff'
    Invoke-GitikKey 27
    Invoke-GitikKey 27
    if ($Extended) {
        # Pin the reviewed commit, compare against the next row, return to it.
        Invoke-GitikKey 86
        Invoke-GitikKey 40
        Invoke-GitikKey 187
        Start-Sleep -Milliseconds $OpenDelay
        Save-GitikFrame '04a-compare'
        Invoke-GitikKey 27
    }
    Invoke-GitikKey 87
    Save-GitikFrame '05-worktree'
    if ($Extended) {
        Invoke-GitikKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Save-GitikFrame '05a-unstaged'
        # Preview staging the current hunk. Never confirm a write.
        Invoke-GitikKey 83
        Save-GitikFrame '05b-stage-preview'
        Invoke-GitikKey 27
        Invoke-GitikKey 27
        Invoke-GitikKey 27
        Invoke-GitikKey 72
        # Choose origin/feat/review (two commits behind HEAD) as rebase base.
        1..4 | ForEach-Object { Invoke-GitikKey 40 }
        Invoke-GitikKey 121 -Shift
        [GitikSmoke]::Filter($window, $app.Id, 'interactive')
        Start-Sleep -Milliseconds $Delay
        Save-GitikFrame '05c-actions'
        Invoke-GitikKey 13
        Save-GitikFrame '05d-rebase-form'
        Invoke-GitikKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Save-GitikFrame '05e-rebase-plan'
        Invoke-GitikKey 27
    }
    Invoke-GitikKey 75 -Ctrl
    Save-GitikFrame '06-commands'
    Invoke-GitikKey 27
    if (@($events.sha256 | Sort-Object -Unique).Count -lt 5) { throw 'Unexpectedly few distinct frames' }
} finally {
    if (-not $app.HasExited) {
        [void]$app.CloseMainWindow()
        if (-not $app.WaitForExit(5000)) { Write-Warning 'Test client did not close within 5 seconds' }
    }
    if ($diagnostics.Wait(1000)) {
        Set-Content -LiteralPath (Join-Path $out 'stderr.log') -Value $diagnostics.Result -Encoding utf8
    }
    [ordered]@{ build = (Get-FileHash -LiteralPath $exe).Hash; fixture = $manifest.results.demo.head
        frames = $events; process_exited = $app.HasExited; theme = $Theme; extended = $Extended.IsPresent
        exit_code = if ($app.HasExited) { $app.ExitCode } else { $null } } | ConvertTo-Json -Depth 5 |
        Set-Content -LiteralPath (Join-Path $out 'capture.json') -Encoding utf8
    $app.Dispose()
    python -B $helper after $out
    if ($LASTEXITCODE -ne 0) { throw 'The demo changed during the preview-only session' }
}
