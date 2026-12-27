#requires -Version 7.2
# Capture only the test process. No repository, network or installation is required.
param(
    [Parameter(Mandatory)][string]$Output,
    [string]$Binary = 'target/release/gitik.exe'
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/smoke-ui.ps1" -CheckOnly | Out-Null
$exe = (Get-Item -LiteralPath $Binary).FullName
$folder = (New-Item -ItemType Directory -Path $Output).FullName
$frames = [ordered]@{}
$previous = [GitikSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    foreach ($scenario in @('missing-git','newer-profile','broken-profile')) {
        $profile = (New-Item -ItemType Directory -Path (Join-Path $folder $scenario)).FullName
        $db = Join-Path $profile 'profile.sqlite3'
        if ($scenario -eq 'newer-profile') {
            python -B -c "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); c.execute('PRAGMA user_version=2'); c.close()" $db
            if ($LASTEXITCODE) { throw 'Failed to create the newer profile' }
        } elseif ($scenario -eq 'broken-profile') {
            [IO.File]::WriteAllText($db, 'Invalid SQLite test bytes')
        }
        $start = [Diagnostics.ProcessStartInfo]::new($exe)
        $start.WorkingDirectory = $folder
        $start.UseShellExecute = $false
        $start.ArgumentList.Add('--profile')
        $start.ArgumentList.Add($profile)
        foreach ($key in @($start.Environment.Keys)) {
            if ($key -like 'GIT_*') { [void]$start.Environment.Remove($key) }
        }
        $start.Environment['GIT_ALLOW_PROTOCOL'] = 'file'
        $start.Environment['GIT_CONFIG_NOSYSTEM'] = '1'
        $start.Environment['HOME'] = $profile
        $start.Environment['USERPROFILE'] = $profile
        if ($scenario -eq 'missing-git') {
            $start.Environment['PATH'] = $profile
        } else {
            $before = (Get-FileHash -LiteralPath $db).Hash
        }
        $app = [Diagnostics.Process]::Start($start)
        $watch = [Diagnostics.Stopwatch]::StartNew()
        try {
            do {
                Start-Sleep -Milliseconds 100
                $app.Refresh()
                if ($app.HasExited -or $watch.Elapsed.TotalSeconds -gt 30) { throw "No window in $scenario" }
                $window = $app.MainWindowHandle
            } until ($window -ne [IntPtr]::Zero)
            Start-Sleep -Milliseconds 1400
            [void][GitikSmoke]::Check($window,$app.Id)
            $rect = [GitikSmoke+Rect]::new()
            if (![GitikSmoke]::GetClientRect($window,[ref]$rect)) { throw 'No client area' }
            $image = [Drawing.Bitmap]::new($rect.right,$rect.bottom)
            try {
                $graphics = [Drawing.Graphics]::FromImage($image)
                try {
                    $dc = $graphics.GetHdc()
                    try {
                        [void][GitikSmoke]::Check($window,$app.Id)
                        if (![GitikSmoke]::PrintWindow($window,$dc,3)) { throw 'No frame' }
                    } finally { $graphics.ReleaseHdc($dc) }
                } finally { $graphics.Dispose() }
                $image.Save("$folder/$scenario.png",[Drawing.Imaging.ImageFormat]::Png)
            } finally { $image.Dispose() }
        } finally {
            if (!$app.HasExited) { [void]$app.CloseMainWindow() }
            if (!$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw 'Unclean exit' }
            $app.Dispose()
        }
        if ($scenario -ne 'missing-git') {
            if ((Get-FileHash -LiteralPath $db).Hash -ne $before -or
                (Test-Path -LiteralPath (Join-Path $profile 'warm.sqlite3'))) {
                throw "Profile modified in $scenario"
            }
        }
        $frames[$scenario] = (Get-FileHash -LiteralPath "$folder/$scenario.png").Hash
    }
} finally { [void][GitikSmoke]::SetThreadDpiAwarenessContext($previous) }
[ordered]@{binary = (Get-FileHash -LiteralPath $exe).Hash; unchanged_profiles = 2; frames = $frames} |
    ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$folder/startup.json" -Encoding utf8
