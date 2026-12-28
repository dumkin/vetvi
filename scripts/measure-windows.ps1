#requires -Version 7.2
<#
.SYNOPSIS
    Sample first rendered rows and idle resource use in disposable Gitik fixtures.
.DESCRIPTION
    The detector uses Gitik's native graph palette and saves a frame for inspection.
    The sampling interval and PrintWindow overhead are included in elapsed times.
#>
param(
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$Output,
    [ValidateSet('regular','million','million-no-graph')]
    [string[]]$Fixtures = @('regular','million','million-no-graph'),
    [ValidateRange(1, 600)][int]$SettleSeconds = 4,
    [ValidateRange(1, 600)][int]$IdleSeconds = 8,
    [ValidateRange(1, 200)][int]$Reopens = 1,
    [ValidateRange(0, 200)][int]$CacheMisses = 0,
    [ValidateRange(5, 180)][int]$Timeout = 45,
    [switch]$Trace,
    [switch]$CheckOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot\smoke-ui.ps1" -CheckOnly | Out-Null
if (-not ('GitikMetrics' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Diagnostics;
using System.Collections.Generic;
using System.ComponentModel;

public sealed class GitikMetrics : IDisposable {
    [DllImport("kernel32.dll", SetLastError=true)] static extern IntPtr CreateJobObject(IntPtr sa, string name);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError=true)] static extern bool QueryInformationJobObject(
        IntPtr job, int kind, [Out] byte[] memory, uint count, out uint size);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    private readonly IntPtr job;
    public GitikMetrics() {
        job = CreateJobObject(IntPtr.Zero, null);
        if(job == IntPtr.Zero) throw new Win32Exception();
    }
    public void Attach(Process process) {
        if(!AssignProcessToJobObject(job, process.Handle)) throw new Win32Exception();
    }
    public void Dispose() { CloseHandle(job); }
    private byte[] Query(int kind) {
        byte[] memory = new byte[kind == 1 ? 48 : 8192];
        uint size;
        if(!QueryInformationJobObject(job, kind, memory, (uint)memory.Length, out size))
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Job query " + kind + " failed");
        return memory;
    }
    public long CpuTicks() {
        var info = Query(1);
        return BitConverter.ToInt64(info,0) + BitConverter.ToInt64(info,8);
    }
    public long[] Sample(int parent) {
        var info = Query(3);
        long[] rss = new long[5];
        int count = BitConverter.ToInt32(info,4);
        for(int i = 0; i < count; ++i) {
            var pid = (int)BitConverter.ToUInt64(info,8+i*8);
            try {
                using(var p = Process.GetProcessById(pid)) {
                    long bytes = p.WorkingSet64;
                    if(pid == parent) rss[0] = bytes;
                    else { rss[1] += bytes; rss[2]++; }
                    rss[3] += bytes;
                }
            } catch(ArgumentException) { } catch(InvalidOperationException) { }
        }
        rss[4] = CpuTicks();
        return rss;
    }
    // Only inspect our own client area. Detect the trust button or repeated
    // turquoise graph strokes at several vertical positions in the graph column.
    public static bool Visible(IntPtr data, int stride, int width, int height, bool trust) {
        int bands = 0;
        int minX = trust ? width/2 : width/5;
        int maxX = trust ? width*9/10 : width*2/5;
        for(int y = trust ? height/2 : height/4; y < height*4/5; y += 6) {
            int hits = 0;
            for(int x = minX; x < maxX; x++) {
                int c = Marshal.ReadInt32(data,y*stride+4*x);
                int b=c&255, g=(c>>8)&255, r=(c>>16)&255;
                if (g-r > 86 && b-r > 66 && g > b && g-b < 31 && g >= 105) hits++;
            }
            if(hits >= (trust ? 42 : 1)) bands++;
        }
        return bands >= (trust ? 3 : 14);
    }
}
'@
}
if ($CheckOnly) { return }
$binaryPath = (Get-Item -LiteralPath $Binary).FullName
if ((Split-Path $binaryPath -Leaf) -ne 'gitik.exe') { throw 'Expected gitik.exe' }
$out = (New-Item -ItemType Directory -Path $Output).FullName
$digest = (Get-FileHash $binaryPath).Hash
$root = Split-Path -Parent $PSScriptRoot
$homeDir = (New-Item -ItemType Directory -Path "$out\home").FullName

function Wait-GitikPixels([bool]$Trust) {
    $deadline = $watch.Elapsed.TotalSeconds + $Timeout
    while ($watch.Elapsed.TotalSeconds -lt $deadline) {
        if ($app.HasExited) { throw 'Gitik exited during startup' }
        $app.Refresh()
        $window = $app.MainWindowHandle
        if ($window -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 15; continue }
        [void][GitikSmoke]::Check($window, $app.Id)
        $rect = [GitikSmoke+Rect]::new()
        if (-not [GitikSmoke]::GetClientRect($window, [ref]$rect)) { throw 'No client area' }
        $image = [Drawing.Bitmap]::new($rect.right, $rect.bottom, [Drawing.Imaging.PixelFormat]::Format32bppRgb)
        try {
            $graphics = [Drawing.Graphics]::FromImage($image)
            try {
                $dc = $graphics.GetHdc()
                try {
                    if (-not [GitikSmoke]::PrintWindow($window, $dc, 3)) { throw 'PrintWindow failed' }
                } finally { $graphics.ReleaseHdc($dc) }
            } finally { $graphics.Dispose() }
            $pixels = $image.LockBits([Drawing.Rectangle]::new(0,0,$image.Width,$image.Height),
                                      [Drawing.Imaging.ImageLockMode]::ReadOnly,$image.PixelFormat)
            try {
                $found = [GitikMetrics]::Visible($pixels.Scan0,$pixels.Stride,$pixels.Width,$pixels.Height,$Trust)
            } finally { $image.UnlockBits($pixels) }
            $time = $watch.ElapsedMilliseconds
            $sample = $job.Sample($app.Id)
            $startup.Add(@($time, $sample[0], $sample[1], $sample[2], $sample[3], $sample[4]))
            if ($found -or $watch.Elapsed.TotalSeconds -gt $deadline - 0.2) {
                $suffix = if ($Trust) { 'trust' } else { 'graph' }
                $image.Save("$prefix-$suffix.png", [Drawing.Imaging.ImageFormat]::Png)
                if ($found) { return $time }
            }
        } finally { $image.Dispose() }
        Start-Sleep -Milliseconds 25
    }
    throw 'Timed out waiting for Gitik pixels'
}

function Measure-GitikRun([string]$Fixture, [bool]$First, [int]$Trial = 0, [switch]$Cold) {
    $phase = if ($First) { 'fresh' } elseif ($Cold) { 'cold' } else { 'reopen' }
    $prefix = Join-Path $out "$Fixture-$phase"
    if ($Trial -gt 0) { $prefix += '-{0:000}' -f $Trial }
    $repo = (Get-Item -LiteralPath "$root\target\fixtures\$Fixture").FullName
    $profilePath = Join-Path $out "profile-$Fixture"
    if ($Cold) {
        # Clone only the trust/preferences database of this completed fixture.
        # Never touch a user's profile, delete files or evict the OS cache.
        $source = Join-Path $profilePath 'profile.sqlite3'
        if (Test-Path -LiteralPath "$source-wal") { throw 'Trust database is still open' }
        $profilePath = (New-Item -ItemType Directory -Path "$prefix-profile").FullName
        Copy-Item -LiteralPath $source -Destination $profilePath
    }
    $start = [Diagnostics.ProcessStartInfo]::new($binaryPath)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $out
    foreach ($arg in @('--profile',$profilePath,$repo)) { $start.ArgumentList.Add($arg) }
    foreach ($key in @($start.Environment.Keys)) {
        if ($key -like 'GIT_*') { [void]$start.Environment.Remove($key) }
    }
    foreach ($key in @('HOME','USERPROFILE','XDG_CONFIG_HOME')) { $start.Environment[$key] = $homeDir }
    $start.Environment['GIT_CONFIG_GLOBAL'] = "$homeDir\no-config"
    $start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
    $start.Environment['GIT_ALLOW_PROTOCOL'] = 'file'
    $start.Environment['GIT_TERMINAL_PROMPT'] = '0'
    if ($Trace) {
        $start.RedirectStandardError = $true
        $start.Environment['GITIK_FRAME_TRACE'] = '1'
    }
    $job = [GitikMetrics]::new()
    $startup = [Collections.Generic.List[object]]::new()
    $idle = [Collections.Generic.List[object]]::new()
    $result = [ordered]@{ fixture = $Fixture; phase = $phase; sha256 = $digest; success = $false
        cols = @('ms','app_ws_bytes','children_ws_bytes','children','combined_ws_bytes','job_cpu_100ns')
        startup = $startup; idle = $idle; boot_cache = 'OS cache unchanged' }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $app = [Diagnostics.Process]::Start($start)
    if ($Trace) { $stderr = $app.StandardError.ReadToEndAsync() }
    try {
        $job.Attach($app)
        if ($First) {
            $result.trust_ms = Wait-GitikPixels $true
            $result.accept_ms = $watch.ElapsedMilliseconds
            [GitikSmoke]::Press($app.MainWindowHandle, $app.Id, 13, 17)
        }
        $result.graph_ms = Wait-GitikPixels $false
        if ($First) { $result.after_trust_ms = $result.graph_ms - $result.accept_ms }
        Write-Output "$Fixture $phase first graph $($result.graph_ms) ms"
        if (-not $First -and $Trial -eq 0) {
            Start-Sleep -Seconds $SettleSeconds
            $result.settle_seconds = $SettleSeconds
            $startIdle = $watch.Elapsed.TotalMilliseconds
            $cpu = $job.CpuTicks()
            do {
                $sample = $job.Sample($app.Id)
                $idle.Add(@($watch.ElapsedMilliseconds,$sample[0],$sample[1],$sample[2],$sample[3],$sample[4]))
                Start-Sleep -Milliseconds 200
            } while ($watch.Elapsed.TotalMilliseconds - $startIdle -lt 1000 * $IdleSeconds)
            $result.idle_ms = $watch.Elapsed.TotalMilliseconds - $startIdle
            $result.one_core_percent = [Math]::Round(($job.CpuTicks() - $cpu) / 100 / $result.idle_ms, 3)
            $result.peak_idle_mib = [Math]::Round((($idle | ForEach-Object { $_[4] } | Measure-Object -Maximum).Maximum / 1MB),2)
            Write-Output "$Fixture idle peak $($result.peak_idle_mib) MiB, CPU $($result.one_core_percent)%"
        }
        $result.success = -not $app.HasExited
    } finally {
        if (-not $app.HasExited) { [void]$app.CloseMainWindow(); [void]$app.WaitForExit(5000) }
        $result.closed = $app.HasExited
        if ($Trace -and $stderr.Wait(1500)) {
            $result.load_us = [ordered]@{}
            $result.updates = @($stderr.Result -split '\r?\n' | Where-Object {
                if ($_ -match '^load,(\w+),(\d+)$' -and -not $result.load_us.Contains($Matches[1])) {
                    $result.load_us[$Matches[1]] = [long]$Matches[2]
                }
                $_ -match '^frame,\d+,\d+,\w+,\d+,\d+$'
            })
        }
        $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$prefix.json" -Encoding utf8
        $app.Dispose()
        $job.Dispose()
    }
}

function Write-GitikSeries([string]$Fixture, [string]$Phase, [int]$Count) {
    $runs = @(Get-ChildItem -Path "$out/$Fixture-$Phase*.json" | Sort-Object Name |
        ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json })
    if ($runs.Count -ne $Count -or @($runs | Where-Object {
        -not $_.success -or -not $_.closed -or $_.sha256 -ne $digest -or
            $_.fixture -ne $Fixture -or $_.phase -ne $Phase
    }).Count) { throw 'Incomplete or mixed sample set' }
    $times = @($runs.graph_ms | Sort-Object)
    $label = if ($Phase -eq 'reopen') { $Fixture } else { "$Fixture-$Phase" }
    [ordered]@{
        fixture = $Fixture; phase = $Phase; sha256 = $digest; n = $times.Count
        sorted_graph_ms = $times
        median_ms = ($times[[Math]::Floor(($Count-1)/2)] + $times[[Math]::Floor($Count/2)]) / 2
        p95_ms = $times[[Math]::Ceiling(0.95 * $Count)-1]
        max_ms = $times[-1]
    } | ConvertTo-Json | Set-Content -LiteralPath "$out/$label-distribution.json" -Encoding utf8
}

$previous = [GitikSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    foreach ($fixture in $Fixtures) {
        Measure-GitikRun $fixture $true
        for ($trial = 1; $trial -lt $Reopens; $trial++) {
            Measure-GitikRun $fixture $false $trial
        }
        Measure-GitikRun $fixture $false
        if ($Reopens -gt 1) {
            Write-GitikSeries $fixture 'reopen' $Reopens
        }
        for ($trial = 1; $trial -le $CacheMisses; $trial++) {
            Measure-GitikRun $fixture $false $trial -Cold
        }
        if ($CacheMisses -gt 0) {
            Write-GitikSeries $fixture 'cold' $CacheMisses
        }
    }
} finally { [void][GitikSmoke]::SetThreadDpiAwarenessContext($previous) }
