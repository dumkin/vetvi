#requires -Version 7.2
<#
.SYNOPSIS
    Capture the Windows Vetvi demo in an interactive, otherwise idle QA session.
.DESCRIPTION
    Launches a new process with a private profile, verifies its main window and
    process ownership before every shortcut and captures that window only.
    Never takes a desktop screenshot. Inspect the PNGs before recording results.
#>
[CmdletBinding()]
param(
    [string]$Binary = "$PSScriptRoot\..\target\release\vetvi.exe",
    [string]$Output = "$PSScriptRoot\..\target\qa\ui-$([DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff'))",
    [ValidateRange(960, 4096)][int]$Width = 1720,
    [ValidateRange(600, 2160)][int]$Height = 1000,
    [ValidateRange(200, 10000)][int]$Delay = 800,
    [ValidateRange(1000, 60000)][int]$OpenDelay = 4500,
    [ValidateSet('auto','dark','light')][string]$Theme = 'auto',
    [switch]$Extended,
    [switch]$Workspace,
    # Capture key badges without sending system-wide keystrokes.
    [switch]$Hints,
    # Inspect only this process's UI Automation subtree, without a narrator.
    [switch]$Accessibility,
    # Compare two known PNGs in a new checkout with an unrelated disk version.
    [switch]$Images,
    # Writes only in the new, isolated recovery fixture. Does not open the demo.
    [switch]$Recovery,
    # Submit each local form exactly once in a new private checkout.
    [switch]$LocalForms,
    # Only writes in a new 13-pair case-insensitive checkout.
    [switch]$Aliases,
    # Measure S/U in a fresh checkout, with one modified tracked file.
    [ValidateRange(0, 500)][int]$IndexCycles = 0,
    [ValidateRange(1, 100000)][int]$IndexFiles = 1,
    [ValidateSet('Minimal', 'FsCacheLfs', 'CustomHooks')][string]$IndexConfig = 'Minimal',
    # Verify an unsuccessful Stage and the next successful retry in the same window.
    [switch]$IndexRollback,
    # Exercise consecutive pointer clicks in each direction on a fresh working tree.
    [switch]$IndexBurst,
    [ValidateSet('Files', 'Five', 'Preview', 'Current', 'Keys', 'Edit', 'Resize', 'Bulk', 'Scroll', 'Overlap')][string]$BurstScenario = 'Files',
    [ValidateRange(1, 50)][int]$FiveRounds = 1,
    [ValidateRange(0, 1000)][int]$IndexInterval = 100,
    [switch]$CheckOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [IntPtr]::Size -ne 8) { throw 'Windows x64 required' }
Add-Type -AssemblyName System.Drawing.Common
. "$PSScriptRoot/ui-ready.ps1"
if (-not ('VetviSmoke' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class VetviSmoke {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int left, top, right, bottom; }
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr insertAfter,
        int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint key, uint mode);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [StructLayout(LayoutKind.Sequential)]
    struct Point { public int x, y; }
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd, ref Point point);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint sender, uint receiver, bool attach);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] keys);

    public static uint Check(IntPtr hwnd, uint expected) {
        uint pid;
        uint target = GetWindowThreadProcessId(hwnd, out pid);
        if (hwnd == IntPtr.Zero || target == 0 || pid != expected || !IsWindowVisible(hwnd))
            throw new InvalidOperationException("The new Vetvi window is unavailable.");
        return target;
    }
    static void Key(IntPtr hwnd, uint pid, ushort code, bool up) {
        uint info = 1u | (MapVirtualKey(code, 0) << 16) | (up ? 0xc0000000u : 0u)
            | (code == 0x28 ? 0x01000000u : 0u);
        Check(hwnd, pid);
        if (!PostMessage(hwnd, up ? 0x101u : 0x100u, (IntPtr)code, (IntPtr)info))
            throw new InvalidOperationException("Unable to post a Vetvi key event.");
    }
    // Use the target window's screen coordinates without moving the mouse.
    public static void Wheel(IntPtr hwnd, uint pid, int x, int y, bool down) {
        Check(hwnd, pid);
        var point = new Point { x=x, y=y };
        if (!ClientToScreen(hwnd, ref point))
            throw new InvalidOperationException("Cannot locate the test window.");
        int location = ((int)checked((short)point.y) << 16) | (checked((short)point.x) & 65535);
        int distance = (down ? -120 : 120) << 16;
        if (!PostMessage(hwnd, 0x020a, (IntPtr)distance, (IntPtr)location))
            throw new InvalidOperationException("Cannot scroll the Vetvi window.");
    }
    // Use only the private window's message queue. Do not move the desktop
    // cursor, capture other windows or inject system-wide mouse input.
    static IntPtr Position(IntPtr hwnd, uint pid, int x, int y) {
        Check(hwnd, pid);
        var origin = new Point();
        Rect size;
        if (!ClientToScreen(hwnd, ref origin) || !GetClientRect(hwnd, out size))
            throw new InvalidOperationException("Cannot locate the test window.");
        x -= origin.x;
        y -= origin.y;
        if (x < 0 || x >= size.right || y < 0 || y >= size.bottom)
            throw new InvalidOperationException("Target is outside the private window.");
        return (IntPtr)((y << 16) | (x & 65535));
    }
    public static void WheelAt(IntPtr hwnd, uint pid, int x, int y, bool down) {
        int point = Position(hwnd, pid, x, y).ToInt32();
        Wheel(hwnd, pid, point & 65535, point >> 16, down);
    }
    public static void DragDivider(IntPtr hwnd, uint pid, int x, int y, int distance) {
        IntPtr from = Position(hwnd, pid, x, y);
        IntPtr to = Position(hwnd, pid, x, y + distance);
        if (!PostMessage(hwnd, 0x0200, IntPtr.Zero, from) ||
            !PostMessage(hwnd, 0x0201, (IntPtr)1, from))
            throw new InvalidOperationException("Cannot start the divider drag.");
        for (int i = 1; i <= 6; i++) {
            System.Threading.Thread.Sleep(36);
            if (!PostMessage(hwnd, 0x0200, (IntPtr)1, Position(hwnd, pid, x, y + distance * i / 6)))
                throw new InvalidOperationException("Cannot move the divider.");
        }
        Check(hwnd, pid);
        if (!PostMessage(hwnd, 0x0202, IntPtr.Zero, to))
            throw new InvalidOperationException("Cannot release the divider.");
    }
    public static void PointAt(IntPtr hwnd, uint pid, int x, int y, bool click) {
        IntPtr location = Position(hwnd, pid, x, y);
        if (!PostMessage(hwnd, 0x0200, IntPtr.Zero, location) ||
            (click && (!PostMessage(hwnd, 0x0201, (IntPtr)1, location) ||
                       !PostMessage(hwnd, 0x0202, IntPtr.Zero, location))))
            throw new InvalidOperationException("Cannot click a Vetvi row.");
    }
    public static void Filter(IntPtr hwnd, uint pid, string text) {
        // WM_CHAR goes to the focused filter inside this window. It does
        // not depend on the installed keyboard layout or the menu order.
        foreach (char c in text) {
            Check(hwnd, pid);
            if (!PostMessage(hwnd, 0x102u, (IntPtr)c, (IntPtr)1))
                throw new InvalidOperationException("Cannot filter Vetvi actions.");
        }
    }
    public static void Press(IntPtr hwnd, uint pid, ushort code, ushort modifier) {
        WithModifier(hwnd, pid, modifier, () => {
            Key(hwnd, pid, code, false);
            Key(hwnd, pid, code, true);
            if (modifier != 0) System.Threading.Thread.Sleep(180);
        });
    }
    public static void WithModifier(IntPtr hwnd, uint pid, ushort modifier, Action action) {
        // GPUI reads GetKeyState on its own event queue. Share only the new
        // Vetvi window's queue for a modifier, never dispatch global input.
        uint sender = GetCurrentThreadId(), target = Check(hwnd, pid);
        if (modifier != 0 && !AttachThreadInput(sender, target, true))
            throw new InvalidOperationException("Cannot reach the Vetvi keyboard queue.");
        try {
            if (modifier != 0) {
                var keys = new byte[256];
                keys[modifier] = keys[modifier == 17 ? 162 : 160] = 0x80;
                if (!SetKeyboardState(keys)) throw new InvalidOperationException("Cannot prepare modifier.");
                Key(hwnd, pid, modifier, false);
            }
            action();
        } finally {
            if (modifier != 0) {
                try {
                    SetKeyboardState(new byte[256]);
                    Key(hwnd, pid, modifier, true);
                } finally {
                    AttachThreadInput(sender, target, false);
                }
            }
        }
    }
}
'@
}
if ($CheckOnly) { Write-Output 'Windows capture helper compiled. No application launched.'; return }
if ($BurstScenario -ne 'Files' -and !$IndexBurst) { throw 'BurstScenario requires IndexBurst.' }
if ($IndexInterval -lt 30 -and $BurstScenario -ne 'Five') { throw 'Only Five supports intervals below 30 ms.' }
if ($IndexBurst -and $IndexCycles) { throw 'Select one staging scenario.' }
$indexTest = $IndexBurst -or ($IndexCycles -gt 0)
if (!$indexTest -and $IndexConfig -ne 'Minimal') { throw 'Select a staging scenario.' }
if (!$IndexCycles -and $IndexRollback) { throw 'IndexRollback requires IndexCycles.' }

$root = Split-Path -Parent $PSScriptRoot
$repo = Join-Path $root 'target\fixtures\demo'
if (!$Images -and !$indexTest) {
    $manifest = Get-Content -LiteralPath "$repo.json" -Raw | ConvertFrom-Json
    if ($manifest.preset -ne 'demo' -or (Get-Item -LiteralPath $repo).LinkType -or
        (Get-Item -LiteralPath "$repo\.git" -Force).LinkType -or
        (Get-Content -LiteralPath "$repo\.git\HEAD" -Raw).Trim() -ne 'ref: refs/heads/feat/review') {
        throw 'Generate a fresh target/fixtures/demo with scripts/fixtures.py first.'
    }
}
$exe = (Get-Item -LiteralPath $Binary).FullName
if ((Split-Path -Leaf $exe) -ne 'vetvi.exe') { throw 'Expected a Vetvi executable' }
$out = (New-Item -ItemType Directory -Path $Output).FullName
$profileDir = Join-Path $out 'profile'
$isolated = (New-Item -ItemType Directory -Path (Join-Path $out 'home')).FullName
$helper = Join-Path $PSScriptRoot 'ui_fixture.py'
if ([int]$Aliases.IsPresent + [int]$Recovery.IsPresent + [int]$LocalForms.IsPresent + [int]$Accessibility.IsPresent + [int]$Images.IsPresent + [int]$indexTest -gt 1) {
    throw 'Select one disposable scenario at a time.'
}
$fixtureArgs = @()
if ($Images) {
    $fixtureArgs += '--images'
    $repo = Join-Path $out 'sweep'
}
if ($IndexBurst) {
    $fixtureArgs += switch ($BurstScenario) {
        'Bulk' { '--bulk' }
        'Five' { '--five' }
        default { '--burst' }
    }
    $repo = Join-Path $out 'sweep'
}
if ($IndexCycles) {
    $fixtureArgs += @('--staging', "$IndexFiles")
    $repo = Join-Path $out 'sweep'
}
python -B $helper before $out --theme $Theme.ToLowerInvariant() @fixtureArgs
if ($LASTEXITCODE -ne 0) { throw 'The fixture or test profile failed validation' }
$fixtureHead = (Get-Content -LiteralPath "$out/before.json" -Raw | ConvertFrom-Json).head
if ($Aliases) {
    $repo = Join-Path $out 'aliases'
    python -B $helper aliases $out
    if ($LASTEXITCODE -ne 0) { throw 'Could not create the private aliases fixture' }
}
if ($Recovery -or $LocalForms) {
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
if ($indexTest) { $start.Environment['VETVI_QA_NO_ACTIVATE'] = '1' }
if ($indexTest -and $IndexConfig -in @('FsCacheLfs', 'CustomHooks')) {
    # Exercise the common Git for Windows settings without loading a user's
    # config. The generated tree has no LFS attributes or remote transfers.
    $config = Join-Path $isolated 'staging.gitconfig'
    $globalGit = [IO.Directory]::CreateDirectory((Join-Path $isolated 'git'))
    '*.local-only' | Set-Content -LiteralPath (Join-Path $globalGit.FullName 'ignore') -Encoding utf8NoBOM
    '*.doc diff=astextplain' | Set-Content -LiteralPath (Join-Path $globalGit.FullName 'attributes') -Encoding utf8NoBOM
    @'
[core]
    fscache = true
[filter "lfs"]
    clean = git-lfs clean -- %f
    smudge = git-lfs smudge -- %f
    process = git-lfs filter-process
    required = true
'@ | Set-Content -LiteralPath $config -Encoding utf8NoBOM
    if ($IndexConfig -eq 'CustomHooks') {
        # An empty custom hook directory alone changes post-write verification.
        [void][IO.Directory]::CreateDirectory((Join-Path $repo '.git/qa-hooks'))
        "[core]`n    hooksPath = .git/qa-hooks" | Add-Content -LiteralPath $config -Encoding utf8NoBOM
    }
    $start.Environment['GIT_CONFIG_GLOBAL'] = $config
}
$start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
$start.Environment['GIT_ATTR_NOSYSTEM'] = '1'
$start.Environment['GIT_ALLOW_PROTOCOL'] = 'file'
$start.Environment['GIT_TERMINAL_PROMPT'] = '0'
$start.Environment['GIT_NO_LAZY_FETCH'] = '1'
$start.Environment['RUST_BACKTRACE'] = '1'
$events = [Collections.Generic.List[object]]::new()
$watch = [Diagnostics.Stopwatch]::StartNew()

function Invoke-VetviKey([ushort]$Code, [switch]$Ctrl, [switch]$Shift) {
    if ($app.HasExited) { throw 'Vetvi exited before completing the keyboard route' }
    $modifier = if ($Ctrl) { 17 } elseif ($Shift) { 16 } else { 0 }
    [VetviSmoke]::Press($window, $app.Id, $Code, $modifier)
    Start-Sleep -Milliseconds $Delay
}

function Read-VetviAccessibility([string]$Phase, [string]$Expected, [string]$Content, [switch]$Present) {
    [void][VetviSmoke]::Check($window, $app.Id)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    if ($null -eq $root -or $root.Current.ProcessId -ne $app.Id) { throw 'Unexpected UIA window' }
    $children = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
    $items = @(foreach ($child in $children) {
        $record = $child.Current
        if ($record.ProcessId -ne $app.Id) { throw 'Unexpected UIA child' }
        if ($record.AutomationId -or $record.HasKeyboardFocus) {
            [pscustomobject]@{id=$record.AutomationId; name=$record.Name
                focused=$record.HasKeyboardFocus; role=$record.ControlType.ProgrammaticName}
        }
    })
    [ordered]@{ phase=$Phase; count=$children.Count; items=$items } |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $out "$Phase-uia.json") -Encoding utf8
    Write-Output "$Phase  $($children.Count) elements"
    $focused = @($items | Where-Object focused)
    $focused | Format-List
    if ($Present) {
        if (!($items | Where-Object { $_.id -eq $Expected -and $_.name -like $Content })) {
            throw "Missing UIA element or unexpected label at $Phase"
        }
        return
    }
    if ($Expected -and ($focused.Count -ne 1 -or $focused[0].id -notlike $Expected -or
        $focused[0].name -notlike $Content)) { throw "Wrong UIA focus or label at $Phase" }
    if ($Phase -eq 'last' -and !($items | Where-Object { $_.id -eq 'workspace.branch' -and
        $_.name -eq 'Current branch: feat/review' })) { throw 'Missing current branch for UIA' }
}

function Measure-VetviIndex {
    Add-Type -AssemblyName UIAutomationClient
    $view = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $branch = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'workspace.branch')
    $file = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'inspector.file.0')
    function Wait-VetviIndexElement($Condition, [string]$Name, [Diagnostics.Stopwatch]$Timer, [switch]$Pending) {
        $timeout = [Diagnostics.Stopwatch]::StartNew()
        $feedback = $null
        do {
            [void][VetviSmoke]::Check($window, $app.Id)
            $row = $view.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $Condition)
            if ($row -and $row.Current.ProcessId -eq $app.Id) {
                $title = $row.Current.Name
                if ($title.StartsWith($Name)) {
                    if ($Timer -and $null -eq $feedback) { $feedback = $Timer.Elapsed.TotalMilliseconds }
                    # A projected row is visible while Git is still working. Do
                    # not inspect the index or send another key until confirmed.
                    if ($title.EndsWith(' · Pending') -eq $Pending.IsPresent) { return $feedback }
                }
            }
            Start-Sleep -Milliseconds 12
        } while ($timeout.Elapsed.TotalSeconds -lt 30)
        throw "Timed out waiting for $Name in the staging fixture"
    }
    # Wait for the generated repository before sending any file shortcuts.
    Wait-VetviIndexElement $branch 'Current branch: main'
    Invoke-VetviKey 87
    Wait-VetviIndexElement $file 'Unstaged'
    Save-VetviFrame '01-unstaged'
    if ($IndexRollback) {
        # CreateNew and DeleteOnClose ensure we own exactly this temporary
        # lock, even if another process happens to touch the fixture.
        $lock = [IO.FileStream]::new((Join-Path $repo '.git/index.lock'),
            [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read,
            4096, [IO.FileOptions]::DeleteOnClose)
        try {
            [VetviSmoke]::Press($window, $app.Id, 83, 0)
            Wait-VetviIndexElement $file 'Staged' -Pending
            Save-VetviFrame 'rollback-pending'
            Wait-VetviIndexElement $file 'Unstaged'
            Save-VetviFrame 'rollback-unstaged'
            python -B $helper locked $out
            if ($LASTEXITCODE) { throw 'The lock test changed the index or lost the diagnostic event.' }
        } finally {
            $lock.Dispose()
        }
        Start-Sleep -Milliseconds $Delay
    }
    $csv = Join-Path $out 'staging.csv'
    for ($i = 1; $i -le $IndexCycles; $i++) {
        foreach ($group in @('Staged', 'Unstaged')) {
            $key = if ($group -eq 'Staged') { 83 } else { 85 }
            $timer = [Diagnostics.Stopwatch]::StartNew()
            [VetviSmoke]::Press($window, $app.Id, $key, 0)
            $first = Wait-VetviIndexElement $file $group $timer
            $timer.Stop()
            python -B $helper $group.ToLowerInvariant() $out
            if ($LASTEXITCODE) { throw "Index mismatch after $group in cycle $i" }
            [pscustomobject]@{ cycle = $i; group = $group; ms = $timer.Elapsed.TotalMilliseconds
                feedback_ms = $first
                files = $IndexFiles; config = $IndexConfig } |
                Export-Csv -NoTypeInformation -Append -LiteralPath $csv
            if ($i -eq 1) { Save-VetviFrame "02-$group" }
            Start-Sleep -Milliseconds $Delay
        }
    }
    Write-Output $csv
}

function Save-VetviFrame([string]$Name) {
    if ($app.HasExited) { throw "Vetvi exited before $Name. Inspect $out\stderr.log." }
    [void][VetviSmoke]::Check($window, $app.Id)
    # PrintWindow paints device pixels. Read the same units, even from a
    # DPI-virtualized PowerShell host. Restore this thread before returning.
    $previous = [VetviSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    if ($previous -eq [IntPtr]::Zero) { throw 'Unable to access physical pixels' }
    try {
        Write-VetviClientArea $Name
    } finally { [void][VetviSmoke]::SetThreadDpiAwarenessContext($previous) }
}

function Write-VetviClientArea([string]$Name) {
    $rect = [VetviSmoke+Rect]::new()
    if (-not [VetviSmoke]::GetClientRect($window, [ref]$rect)) { throw 'Cannot measure Vetvi window' }
    $image = [Drawing.Bitmap]::new($rect.right, $rect.bottom, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
    try {
        $deadline = $watch.ElapsedMilliseconds + $(if ($Recovery) { 60000 } else { 25000 })
        do {
            $graphics = [Drawing.Graphics]::FromImage($image)
            try {
                $dc = $graphics.GetHdc()
                try {
                    [void][VetviSmoke]::Check($window, $app.Id)
                    if (-not [VetviSmoke]::PrintWindow($window, $dc, 3)) { throw 'PrintWindow failed' }
                } finally { $graphics.ReleaseHdc($dc) }
            } finally { $graphics.Dispose() }
            # The modal backdrop dims the tab strip. Wait for it before
            # pressing Escape so a slow Git plan cannot open on the next view.
            $luma = $image.GetPixel(3, 3).GetBrightness()
            $pending = $Name -in @('undone-preview','redone-preview') -and $luma -gt 0.75 * $events[-1].corner_luma
            if ($Name -eq '01-graph' -and $Theme -eq 'dark') {
                $pending = !(Test-VetviDemoFrame $image graph)
            } elseif ($Name -in @('04-diff','05a-unstaged') -and $Theme -eq 'dark' -and $Width -ge 1300) {
                $pending = (Test-VetviDemoFrame $image graph) -or !(Test-VetviDemoFrame $image patch)
            } elseif ($Name -like 'hints-*') {
                $pending = (Test-VetviDemoFrame $image badges) -ne ($Name -eq 'hints-held')
            }
            if ($pending) { Start-Sleep -Milliseconds 250 }
        } while ($pending -and $watch.ElapsedMilliseconds -lt $deadline)
        [void][VetviSmoke]::Check($window, $app.Id)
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
            dpi = [VetviSmoke]::GetDpiForWindow($window); corner_luma = $luma
            sha256 = (Get-FileHash -LiteralPath $png).Hash })
        Write-Output $png
        if ($colors.Count -lt 6) { throw "Blank or unavailable Vetvi client area in $Name" }
        if ($pending) { throw "Timed out waiting for $Name" }
    } finally { $image.Dispose() }
}

$app = [Diagnostics.Process]::Start($start)
$diagnostics = $app.StandardError.ReadToEndAsync()
$routeFailed = $false
try {
    do {
        Start-Sleep -Milliseconds 100
        $app.Refresh()
        if ($app.HasExited -or $watch.Elapsed.TotalSeconds -gt 30) { throw 'Vetvi failed to open' }
        $window = $app.MainWindowHandle
    } until ($window -ne [IntPtr]::Zero)
    [void][VetviSmoke]::Check($window, $app.Id)
    if (-not [VetviSmoke]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, $Width, $Height, 22)) {
        throw 'Cannot resize Vetvi window'
    }
    Start-Sleep -Milliseconds $OpenDelay
    Save-VetviFrame '00-trust'
    if ($IndexBurst) {
        . "$PSScriptRoot/staging-burst.ps1"
        Measure-VetviBurst
        return
    }
    Invoke-VetviKey 13 -Ctrl
    Start-Sleep -Milliseconds $OpenDelay
    if ($IndexCycles) {
        Measure-VetviIndex
        return
    }
    if ($Images) {
        Add-Type -AssemblyName UIAutomationClient
        Read-VetviAccessibility 'initial'
        Invoke-VetviKey 72
        Start-Sleep -Milliseconds $OpenDelay
        Read-VetviAccessibility 'move' 'inspector.file.1' 'manual/start.md → guide.md' -Present
        Invoke-VetviKey 13
        Invoke-VetviKey 13
        Start-Sleep -Milliseconds $OpenDelay
        $modes = @('Side by side', 'Wipe', 'Overlay', 'Difference')
        for ($i = 0; $i -lt $modes.Length; $i++) {
            $mode = $modes[$i]
            Invoke-VetviKey (49 + $i)
            Read-VetviAccessibility $mode 'diff.image' "board.png*$mode*1 of 57600 pixels changed*" -Present
            if ($mode -eq 'Wipe' -or $mode -eq 'Overlay') {
                Invoke-VetviKey 39
                Read-VetviAccessibility "$mode-right" 'diff.image' "*$mode*55 percent" -Present
                Invoke-VetviKey 37
            }
            Save-VetviFrame "image-$mode"
        }
        Invoke-VetviKey 90 -Shift
        Save-VetviFrame 'image-region'
        Invoke-VetviKey 27
        Invoke-VetviKey 87
        Invoke-VetviKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Read-VetviAccessibility 'damaged' 'diff.image' 'board.png*Before 320 by 180 PNG*After unavailable*' -Present
        Save-VetviFrame 'image-truncated'
        return
    }
    if ($Aliases) {
        Invoke-VetviKey 87
        Save-VetviFrame '01-working'
        Invoke-VetviKey 83 -Shift
        Save-VetviFrame '02-blocked-stage-all'
        Invoke-VetviKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '03-index-comparison'
        python -B $helper protected $out
        if ($LASTEXITCODE -ne 0) { throw 'Bulk stage touched the ambiguous checkout' }
        Invoke-VetviKey 27
        Invoke-VetviKey 87
        Invoke-VetviKey 83
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '04-independent-preview'
        Invoke-VetviKey 13 -Ctrl
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '05-independent-staged'
        python -B $helper independent $out
        if ($LASTEXITCODE -ne 0) { throw 'The independent file did not stage safely' }
        return
    }
    if ($LocalForms) {
        $tip = (Get-Content -LiteralPath "$repo\.git\refs\heads\main" -Raw).Trim()
        function Invoke-VetviLocalForm($label, $value, $file, $expected, $phase) {
            Invoke-VetviKey 75 -Ctrl
            [VetviSmoke]::Filter($window, $app.Id, $label)
            Start-Sleep -Milliseconds $Delay
            Invoke-VetviKey 13
            Invoke-VetviKey 65 -Ctrl
            [VetviSmoke]::Filter($window, $app.Id, $value)
            Start-Sleep -Milliseconds $Delay
            Save-VetviFrame "input-$phase"
            Invoke-VetviKey 13
            # A second confirmation would leave the expected ref unchanged.
            $timer = [Diagnostics.Stopwatch]::StartNew()
            while (!(Test-Path -LiteralPath $file) -or (Get-Content -LiteralPath $file -Raw).Trim() -ne $expected) {
                if ($timer.Elapsed.TotalSeconds -gt 30) {
                    Save-VetviFrame "$phase-error"
                    throw "Submitting $label did not complete the operation"
                }
                Start-Sleep -Milliseconds 150
            }
            Start-Sleep -Milliseconds $OpenDelay
            Save-VetviFrame "after-$phase"
        }
        $head = "$repo\.git\HEAD"
        Invoke-VetviLocalForm 'Create tag' 'local-test' "$repo\.git\refs\tags\local-test" $tip 'tag'
        Invoke-VetviLocalForm 'Rename branch' 'renamed' $head 'ref: refs/heads/renamed' 'rename'
        Invoke-VetviLocalForm 'Create branch at revision' 'test/local' $head 'ref: refs/heads/test/local' 'create'
        Invoke-VetviLocalForm 'Switch' 'renamed' $head 'ref: refs/heads/renamed' 'switch'
        foreach ($ref in @('heads\renamed', 'heads\test\local', 'tags\local-test')) {
            if ((Get-Content -LiteralPath "$repo\.git\refs\$ref" -Raw).Trim() -ne $tip) { throw "Wrong tip for $ref" }
        }
        if ((Get-Content -LiteralPath "$repo\sample.txt" -Raw).Trim() -ne 'tracked content') { throw 'Working file changed' }
        return
    }
    if ($Recovery) {
        Save-VetviFrame '01-initial'
        Invoke-VetviKey 75 -Ctrl
        [VetviSmoke]::Filter($window, $app.Id, 'Create branch')
        Start-Sleep -Milliseconds $Delay
        Invoke-VetviKey 13
        [VetviSmoke]::Filter($window, $app.Id, 'test/recovery')
        Start-Sleep -Milliseconds $Delay
        Save-VetviFrame '02-input'
        Invoke-VetviKey 13
        foreach ($phase in @('created','undone','redone')) {
            if ($phase -ne 'created') {
                if ($phase -eq 'undone') { Invoke-VetviKey 90 -Ctrl } else { Invoke-VetviKey 89 -Ctrl }
                Start-Sleep -Milliseconds $OpenDelay
                Save-VetviFrame "$phase-preview"
                Invoke-VetviKey 13 -Ctrl
            }
            $expected = if ($phase -eq 'undone') { 'ref: refs/heads/main' } else { 'ref: refs/heads/test/recovery' }
            $timer = [Diagnostics.Stopwatch]::StartNew()
            while ((Get-Content -LiteralPath "$repo\.git\HEAD" -Raw).Trim() -ne $expected) {
                if ($timer.Elapsed.TotalSeconds -gt 90) {
                    Save-VetviFrame "$phase-error"
                    throw "Recovery step failed at $phase"
                }
                Start-Sleep -Milliseconds 250
            }
            Start-Sleep -Milliseconds $OpenDelay
            Save-VetviFrame $phase
            python -B $helper $phase $out
            if ($LASTEXITCODE -ne 0) { throw "Recovery verification failed at $phase" }
        }
        return
    }
    Save-VetviFrame '01-graph'
    if ($Hints) {
        Save-VetviFrame 'hints-before'
        [VetviSmoke]::WithModifier($window, $app.Id, 17, [Action]{
            Start-Sleep -Milliseconds 550
            Save-VetviFrame 'hints-held' | Out-Null
        })
        Save-VetviFrame 'hints-released'
        Invoke-VetviKey 112
        [VetviSmoke]::Filter($window, $app.Id, 'working_tree')
        Start-Sleep -Milliseconds $Delay
        Save-VetviFrame 'shortcuts'
        Invoke-VetviKey 27
    }
    if ($Accessibility) {
        Add-Type -AssemblyName UIAutomationClient
        if ([VetviSmoke]::GetForegroundWindow() -ne $window) {
            [void][VetviSmoke]::Check($window, $app.Id)
            [void][VetviSmoke]::SetForegroundWindow($window)
            Start-Sleep -Milliseconds $Delay
        }
        if ([VetviSmoke]::GetForegroundWindow() -ne $window) {
            Write-Warning 'Windows kept Vetvi in the background. UIA may report no keyboard focus.'
        }
        Read-VetviAccessibility 'initial'
        Invoke-VetviKey 35
        Read-VetviAccessibility 'last' 'graph.commit.37' '*Create the repository browser*'
        Save-VetviFrame '02-last'
        Invoke-VetviKey 36
        Read-VetviAccessibility 'work' 'graph.wip' 'Working tree*feat/review*'
        Invoke-VetviKey 40
        Invoke-VetviKey 40
        Invoke-VetviKey 40
        Invoke-VetviKey 13
        Read-VetviAccessibility 'files' 'inspector.file.0' 'README.md'
        Invoke-VetviKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Invoke-VetviKey 40
        Read-VetviAccessibility 'patch' 'diff.right.1' 'New side line 1*Vetvi*'
        Save-VetviFrame '03-patch'
        Invoke-VetviKey 37
        Read-VetviAccessibility 'before' 'diff.left.1' 'Old side line 1*Vetvi*'
        Invoke-VetviKey 9 -Shift
        Read-VetviAccessibility 'list' 'inspector.file.0' 'README.md'
        Invoke-VetviKey 50 -Ctrl
        Read-VetviAccessibility 'hidden' 'diff.left.1' 'Old side line 1*Vetvi*'
        Invoke-VetviKey 27
        Read-VetviAccessibility 'return' 'graph.commit.2' '*On feat/review*'
        Save-VetviFrame '04-return'
        return
    }
    if ($Workspace) {
        Invoke-VetviKey 40 -Shift
        Invoke-VetviKey 40 -Shift
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '01a-range'
        Invoke-VetviKey 27
        Invoke-VetviKey 72
        foreach ($command in @('Create branch','Pull mode','Activity logs','Settings')) {
            Invoke-VetviKey 75 -Ctrl
            [VetviSmoke]::Filter($window, $app.Id, $command)
            Start-Sleep -Milliseconds $Delay
            Invoke-VetviKey 13
            Save-VetviFrame ('01b-' + $command.Replace(' ', '-'))
            if ($command -eq 'Settings') {
                Invoke-VetviKey 9
                Save-VetviFrame '01c-appearance'
                Invoke-VetviKey 9
                Save-VetviFrame '01d-history'
            }
            Invoke-VetviKey 27
        }
    }
    Invoke-VetviKey 40
    Invoke-VetviKey 40
    Start-Sleep -Milliseconds $OpenDelay
    Save-VetviFrame '02-commit'
    Invoke-VetviKey 13
    Save-VetviFrame '03-files'
    Invoke-VetviKey 13
    Start-Sleep -Milliseconds $OpenDelay
    Save-VetviFrame '04-diff'
    Invoke-VetviKey 27
    Save-VetviFrame '04-closed'
    if ($Extended) {
        # Pin the reviewed commit, compare against the next row, return to it.
        Invoke-VetviKey 86
        Invoke-VetviKey 40
        Invoke-VetviKey 187
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '04a-compare'
        Invoke-VetviKey 27
    }
    Invoke-VetviKey 87
    Save-VetviFrame '05-worktree'
    if ($Extended) {
        Invoke-VetviKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '05a-unstaged'
        # File actions are read-only until picked. S now stages directly.
        Invoke-VetviKey 121 -Shift
        Save-VetviFrame '05b-file-actions'
        Invoke-VetviKey 27
        Invoke-VetviKey 27
        Invoke-VetviKey 72
        # Choose origin/feat/review (two commits behind HEAD) as rebase base.
        1..4 | ForEach-Object { Invoke-VetviKey 40 }
        Invoke-VetviKey 121 -Shift
        [VetviSmoke]::Filter($window, $app.Id, 'interactive')
        Start-Sleep -Milliseconds $Delay
        Save-VetviFrame '05c-actions'
        Invoke-VetviKey 13
        Save-VetviFrame '05d-rebase-form'
        Invoke-VetviKey 13
        Start-Sleep -Milliseconds $OpenDelay
        Save-VetviFrame '05e-rebase-plan'
        Invoke-VetviKey 27
    }
    Invoke-VetviKey 75 -Ctrl
    Save-VetviFrame '06-commands'
    Invoke-VetviKey 27
    if (@($events.sha256 | Sort-Object -Unique).Count -lt 5) { throw 'Unexpectedly few distinct frames' }
} catch {
    $routeFailed = $true
    throw
} finally {
    if (-not $app.HasExited) {
        [void]$app.CloseMainWindow()
        if (-not $app.WaitForExit(5000)) { Write-Warning 'Test client did not close within 5 seconds' }
    }
    if ($diagnostics.Wait(1000)) {
        Set-Content -LiteralPath (Join-Path $out 'stderr.log') -Value $diagnostics.Result -Encoding utf8
    }
    [ordered]@{ schema_version = 2; build = (Get-FileHash -LiteralPath $exe).Hash; fixture = $fixtureHead
        hints = $Hints.IsPresent; workspace = $Workspace.IsPresent
        frames = $events; process_exited = $app.HasExited; theme = $Theme; extended = $Extended.IsPresent
        exit_code = if ($app.HasExited) { $app.ExitCode } else { $null } } | ConvertTo-Json -Depth 5 |
        Set-Content -LiteralPath (Join-Path $out 'capture.json') -Encoding utf8
    $app.Dispose()
    python -B $helper after $out @fixtureArgs
    if ($LASTEXITCODE -ne 0) {
        if ($routeFailed) { Write-Warning 'The final checkout or profile check also failed.' }
        else { throw 'The final checkout or profile check failed.' }
    }
}
