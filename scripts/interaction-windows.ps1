#requires -Version 7.2
<#
.SYNOPSIS
    Measure keyboard-to-visible-feedback on the Windows demo, including PrintWindow overhead.
.DESCRIPTION
    Use with an interactive desktop, dark theme and the generated demo.
    Only posts events to the new process. A new profile is required on each run.
    Reports the end of a matching GPUI update separately from PrintWindow.
    Does not measure GPU presentation times. Keep startup and idle runs separate.
    With -Files, advance through distinct unstaged files in a new fixture.
    With -Scroll, send 120 wheel steps per direction in a 4097-commit graph
    and a 5000-line patch. Record timestamps separately from captures.
#>
param(
    [Parameter(Mandatory)][string]$Output,
    [string]$Binary = 'target/release/vetvi.exe',
    [ValidateRange(1, 250)][int]$Repetitions = 10,
    [switch]$Files,
    [switch]$Scroll,
    [switch]$CheckOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/measure-windows.ps1" -Binary $Binary -Output $Output -CheckOnly
if (-not ('VetviFeedback' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class VetviFeedback {
    // Probe large solid bands, excluding text and the first and last 1/8.
    // Return the graph cursor Y, -1 for the working tree and -2 for a ready diff.
    public static int State(IntPtr p, int stride, int w, int h) {
        int row = 0;
        bool working = false, hunk = false, insertion = false;
        for (int y = h / 8; y < h * 7 / 8; y += 3) {
            int selected = 0, added = 0, heading = 0;
            for (int x = w * 45 / 100; x < w * 73 / 100; x += 7) {
                switch(Marshal.ReadInt32(p, y*stride + x*4) & 0xffffff) {
                    case 0x2a3d5a: selected++; break;
                    case 0x21312f: added++; break;
                    case 0x2a3343: heading++; break;
                }
            }
            if (row == 0 && selected > w/42) row = y;
            insertion |= added > w/42;
            hunk |= heading > w/42;
        }
        for (int y = h * 8 / 10; y < h; y += 4) {
            int active = 0;
            for (int x = w * 80 / 100; x < w; x += 6)
                if ((Marshal.ReadInt32(p, y*stride + x*4) & 0xffffff) == 0x6edcca) active++;
            working |= active > w/70;
        }
        if (insertion && hunk) return -2;
        if (working) return -1;
        return row;
    }
}
'@
}
if ($Files -and $Scroll) { throw 'Choose one fixture' }
if ($CheckOnly) { return }

$exe = (Get-Item -LiteralPath $Binary).FullName
if ((Split-Path -Leaf $exe) -ne 'vetvi.exe') { throw 'Expected vetvi.exe' }
$out = (New-Item -ItemType Directory -Path $Output).FullName
$repo = if ($Files -or $Scroll) { Join-Path $out 'sweep' } else {
    (Get-Item -LiteralPath "$PSScriptRoot/../target/fixtures/demo").FullName
}
$extra = @()
if ($Files) { $extra += '--files' }
if ($Scroll) { $extra += '--scroll' }
$helper = Join-Path $PSScriptRoot 'ui_fixture.py'
python -B $helper before $out --theme dark @extra
if ($LASTEXITCODE -ne 0) { throw 'Could not prepare the disposable fixture.' }
$homeDir = Join-Path $out 'home'
$start = [Diagnostics.ProcessStartInfo]::new($exe)
$start.UseShellExecute = $false
$start.WorkingDirectory = $out
$start.RedirectStandardError = $true
foreach ($arg in @('--profile', (Join-Path $out 'profile'), $repo)) { $start.ArgumentList.Add($arg) }
foreach ($key in @($start.Environment.Keys)) {
    if ($key -like 'GIT_*') { [void]$start.Environment.Remove($key) }
}
foreach ($key in @('HOME','USERPROFILE','XDG_CONFIG_HOME')) { $start.Environment[$key] = $homeDir }
$start.Environment['GIT_CONFIG_GLOBAL'] = "$homeDir/no-config"
$start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
$start.Environment['GIT_ATTR_NOSYSTEM'] = '1'
$start.Environment['GIT_ALLOW_PROTOCOL'] = 'file'
$start.Environment['GIT_TERMINAL_PROMPT'] = '0'
$start.Environment['VETVI_FRAME_TRACE'] = '1'
$job = [VetviMetrics]::new()
$series = [Collections.Generic.List[object]]::new()
$timer = [Diagnostics.Stopwatch]::StartNew()
$report = [ordered]@{ build = (Get-FileHash -LiteralPath $exe).Hash; rows = $series; success = $false }
$report.distinct_files = [bool]$Files
$report.wheel = [Collections.Generic.List[object]]::new()
$previous = [VetviSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
$app = [Diagnostics.Process]::Start($start)
$stderr = $app.StandardError.ReadToEndAsync()
$image = $null

function Get-VetviFeedback {
    [void][VetviSmoke]::Check($window, $app.Id)
    $graphics = [Drawing.Graphics]::FromImage($image)
    try {
        $dc = $graphics.GetHdc()
        try {
            if (-not [VetviSmoke]::PrintWindow($window, $dc, 3)) { throw 'PrintWindow failed' }
        } finally { $graphics.ReleaseHdc($dc) }
    } finally { $graphics.Dispose() }
    $pixels = $image.LockBits($bounds, [Drawing.Imaging.ImageLockMode]::ReadOnly, $image.PixelFormat)
    try {
        return [VetviFeedback]::State($pixels.Scan0, $pixels.Stride, $image.Width, $image.Height)
    } finally { $image.UnlockBits($pixels) }
}

function Measure-VetviWheel([string]$View, [bool]$Down) {
    $name = if ($Down) { "$View-down" } else { "$View-up" }
    $stamps = [Collections.Generic.List[long]]::new()
    $x = [int]($bounds.Width * 0.46)
    $y = [int]($bounds.Height * 0.55)
    [void](Get-VetviFeedback)
    $crop = [Drawing.Rectangle]::new([int]($bounds.Width * 0.18), $y-120, 600, 240)
    $before = $image.Clone($crop, $image.PixelFormat)
    try {
        $cpu = $job.CpuTicks()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        for ($n = 0; $n -lt 120; $n++) {
            $wait = [int]($n*17 - $clock.Elapsed.TotalMilliseconds)
            if ($wait -gt 0) { [Threading.Thread]::Sleep($wait) }
            $stamps.Add([long](([DateTime]::UtcNow.Ticks - [DateTime]::UnixEpoch.Ticks)/10))
            [VetviSmoke]::Wheel($window, $app.Id, $x, $y, $Down)
        }
        Start-Sleep -Milliseconds 300
        $end = [long](([DateTime]::UtcNow.Ticks - [DateTime]::UnixEpoch.Ticks)/10)
        $sample = $job.Sample($app.Id)
        $report.wheel.Add([ordered]@{ action=$name; posted_us=$stamps; end_us=$end
            job_cpu_ms=($sample[4]-$cpu)/10000; app_ws_bytes=$sample[0]; child_ws_bytes=$sample[1] })
        [void](Get-VetviFeedback)
        $image.Save((Join-Path $out "$name.png"), [Drawing.Imaging.ImageFormat]::Png)
        $changed = 0
        for ($i = 0; $i -lt $crop.Height; $i += 5) {
            for ($j = 0; $j -lt $crop.Width; $j += 7) {
                if ($before.GetPixel($j,$i).ToArgb() -ne $image.GetPixel($j+$crop.X,$i+$crop.Y).ToArgb()) { $changed++ }
            }
        }
        if ($changed -lt 20) { throw "No visible movement during $name" }
    } finally { $before.Dispose() }
}

function Measure-VetviFeedback([string]$Name, [int]$Key, [int]$State) {
    $cpu = $job.CpuTicks()
    $t = $timer.Elapsed.TotalMilliseconds
    $sentUs = [long](([DateTime]::UtcNow.Ticks - [DateTime]::UnixEpoch.Ticks) / 10)
    [VetviSmoke]::Press($window, $app.Id, $Key, 0)
    do {
        $visible = Get-VetviFeedback
        $ms = $timer.Elapsed.TotalMilliseconds - $t
        if ($visible -eq $State -or ($State -gt 0 -and $visible -gt 0 -and [Math]::Abs($visible-$State) -le 4)) {
            $sample = $job.Sample($app.Id)
            $app.Refresh()
            $series.Add([ordered]@{ iteration = $i; action = $Name; ms = [Math]::Round($ms, 2)
                sent_us = $sentUs; update_ms = $null; render_ms = $null
                job_cpu_ms = ($sample[4]-$cpu) / 10000; app_ws_bytes = $sample[0]; child_ws_bytes = $sample[1]
                elapsed_ms = $timer.ElapsedMilliseconds; children = $sample[2]; handles = $app.HandleCount })
            if ($i -eq 0) {
                $image.Save((Join-Path $out "$Name.png"), [Drawing.Imaging.ImageFormat]::Png)
            } elseif ($Files -and $Name -eq 'file' -and ($i % 10 -eq 0 -or $i -eq $Repetitions)) {
                $image.Save((Join-Path $out "file-$i.png"), [Drawing.Imaging.ImageFormat]::Png)
            }
            return
        }
        Start-Sleep -Milliseconds 2
    } while ($ms -lt 8000)
    throw "Expected $Name (state $State), saw $visible. Check last.png"
}

try {
    $job.Attach($app)
    do {
        Start-Sleep -Milliseconds 80
        $app.Refresh()
        if ($app.HasExited -or $timer.Elapsed.TotalSeconds -gt 30) { throw 'Vetvi failed to open' }
        $window = $app.MainWindowHandle
    } until ($window -ne [IntPtr]::Zero)
    [void][VetviSmoke]::Check($window, $app.Id)
    $dpi = [VetviSmoke]::GetDpiForWindow($window)
    if (-not [VetviSmoke]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, [int](1500*$dpi/96), [int](900*$dpi/96), 22)) { throw 'Resize failed' }
    Start-Sleep -Milliseconds 1900
    [VetviSmoke]::Press($window, $app.Id, 13, 17)
    Start-Sleep -Milliseconds 4000
    $r = [VetviSmoke+Rect]::new()
    if (-not [VetviSmoke]::GetClientRect($window,[ref]$r)) { throw 'No client area' }
    $bounds = [Drawing.Rectangle]::new(0,0,$r.right,$r.bottom)
    $image = [Drawing.Bitmap]::new($r.right,$r.bottom,[Drawing.Imaging.PixelFormat]::Format32bppRgb)
    $report.viewport = @($r.right, $r.bottom, $dpi)
    $first = Get-VetviFeedback
    if ($first -le 0) { throw 'Graph not visible at startup' }
    [VetviSmoke]::Press($window, $app.Id, 40, 0)
    Start-Sleep -Milliseconds 600
    $next = Get-VetviFeedback
    if ($next -le $first + 9) { throw 'Could not calibrate graph selection' }
    [VetviSmoke]::Press($window, $app.Id, 38, 0)
    Start-Sleep -Milliseconds 500
    $t = $timer.Elapsed.TotalMilliseconds
    1..12 | ForEach-Object { [void](Get-VetviFeedback) }
    $report.capture_ms = ($timer.Elapsed.TotalMilliseconds - $t) / 12
    $report.start_ticks = $job.CpuTicks()
    $report.start_ms = $timer.ElapsedMilliseconds
    if ($Scroll) {
        $i = 0
        Measure-VetviWheel 'graph' $true
        Measure-VetviWheel 'graph' $false
        Measure-VetviFeedback 'working' 87 -1
        Measure-VetviFeedback 'file' 13 -2
        Start-Sleep -Milliseconds 800
        Measure-VetviWheel 'diff' $true
        Measure-VetviWheel 'diff' $false
        Measure-VetviFeedback 'close' 27 -1
    }
    # Iteration zero is the warm-up and checkpoint capture.
    for ($i = 0; -not $Scroll -and $i -le $Repetitions; $i++) {
        if ($Files) {
            # W also refocuses the files in builds which go to the graph on Esc.
            [VetviSmoke]::Press($window, $app.Id, 87, 0)
            if ($i -gt 0) { [VetviSmoke]::Press($window, $app.Id, 40, 0) }
            Start-Sleep -Milliseconds 180
            if ((Get-VetviFeedback) -ne -1) { throw 'Expected working files' }
        } else {
            Measure-VetviFeedback 'down' 40 $next
            Measure-VetviFeedback 'up' 38 $first
            Measure-VetviFeedback 'working' 87 -1
        }
        Measure-VetviFeedback 'file' 13 -2
        Measure-VetviFeedback 'close' 27 -1
        if (-not $Files) { Measure-VetviFeedback 'head' 72 $first }
        Start-Sleep -Milliseconds 250
    }
    $report.finish_ms = $timer.ElapsedMilliseconds
    $report.finish_ticks = $job.CpuTicks()
    $report.success = $true
} finally {
    if ($null -ne $image) {
        $image.Save((Join-Path $out 'last.png'), [Drawing.Imaging.ImageFormat]::Png)
        $image.Dispose()
    }
    if (-not $app.HasExited) { [void]$app.CloseMainWindow(); [void]$app.WaitForExit(5000) }
    if ($stderr.Wait(1000)) {
        Set-Content -LiteralPath (Join-Path $out 'stderr.log') -Value $stderr.Result
        $frames = @($stderr.Result -split '\r?\n' | Where-Object { $_ -match '^frame,\d+,\d+,\w+,\d+,\d+$' })
        # Match the same row as the visual probe. Ignore updates belonging
        # to the next keystroke and leave absent traces (older builds) null.
        $head = $null
        $cursor = 0
        for ($j = 0; $j -lt $series.Count; $j++) {
            $s = $series[$j]
            $limit = if ($j+1 -lt $series.Count) { $series[$j+1].sent_us } else { [long]::MaxValue }
            $expected = switch ($s.action) {
                'file' { 'diff' }
                'working' { 'working' }
                'close' { 'working' }
                default { 'graph' }
            }
            while ($cursor -lt $frames.Count) {
                $v = $frames[$cursor] -split ','
                $stamp = [long]$v[1]
                if ($stamp -ge $limit) { break }
                $cursor++
                if ($stamp -lt $s.sent_us) {
                    if ($j -eq 0 -and $v[3] -eq 'graph') { $head = [int]$v[4] }
                    continue
                }
                if ($v[3] -ne $expected) { continue }
                if ($Files -and $expected -eq 'diff' -and [int]$v[4] -ne $s.iteration) {
                    $report.success = $false
                    $report.wrong_file = @($s.iteration, [int]$v[4])
                }
                if ($expected -eq 'graph' -and ($null -eq $head -or [int]$v[4] -ne ($head + [int]($s.action -eq 'down')))) { continue }
                $s.update_ms = ($stamp - $s.sent_us) / 1000
                $s.render_ms = [long]$v[2] / 1000
                break
            }
        }
    }
    [void][VetviSmoke]::SetThreadDpiAwarenessContext($previous)
    $report.exited = $app.HasExited
    $app.Dispose()
    $job.Dispose()
    python -B $helper after $out @extra
    if ($LASTEXITCODE -ne 0) { $report.success = $false; throw 'Unexpected change to the fixture.' }
    $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $out 'feedback.json')
    if ($report.Contains('wrong_file')) { throw 'Repeated or skipped a file during the sweep' }
}
