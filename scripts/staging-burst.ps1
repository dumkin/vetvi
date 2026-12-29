# Run inside smoke-ui.ps1 against its disposable, PID-checked window.
function Measure-VetviBurst {
    Add-Type -AssemblyName UIAutomationClient
    $view = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scope = [System.Windows.Automation.TreeScope]::Descendants
    function Find-VetviRow([string]$Id) {
        [void][VetviSmoke]::Check($window, $app.Id)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
        try {
            $element = $view.FindFirst($scope, $condition)
            if ($element -and $element.Current.ProcessId -eq $app.Id) {
                return [pscustomobject]@{ Name = $element.Current.Name; BoundingRectangle = $element.Current.BoundingRectangle }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # The list can replace the row between a lookup and a property read.
            return $null
        }
    }
    function Wait-VetviRow([string]$Id, [string]$Pattern, [switch]$Pending) {
        $deadline = [Diagnostics.Stopwatch]::StartNew()
        do {
            $row = Find-VetviRow $Id
            if ($row -and $row.Name -like $Pattern -and $row.Name.EndsWith(' · Pending') -eq $Pending.IsPresent) { return $row }
            Start-Sleep -Milliseconds 15
        } while ($deadline.Elapsed.TotalSeconds -lt 15)
        $observed = if ($row) { $row.Name } else { 'missing' }
        Save-VetviFrame 'unexpected-state'
        throw "Expected $Pattern at $Id within 15 seconds, last observed $observed"
    }
    function Invoke-VetviRow($Row, [switch]$Click, [switch]$Body) {
        $previous = [VetviSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
        try {
            $bounds = $Row.BoundingRectangle
            $x = [int]($bounds.Right - 24 * [VetviSmoke]::GetDpiForWindow($window) / 96)
            if ($Body) { $x = [int]($bounds.Left + $bounds.Width / 3) }
            $y = [int]($bounds.Top + $bounds.Height / 2)
            [VetviSmoke]::PointAt($window, $app.Id, $x, $y, $Click.IsPresent)
        } finally { [void][VetviSmoke]::SetThreadDpiAwarenessContext($previous) }
    }
    function Test-VetviScroll([string]$Id, [string]$OtherId, [string]$Name) {
        $first = Find-VetviRow $Id
        $other = Find-VetviRow $OtherId
        if (!$first -or !$other) { throw 'Missing scroll anchor.' }
        $previous = [VetviSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
        try {
            $bounds = $first.BoundingRectangle
            $x = [int]($bounds.Left + $bounds.Width / 3)
            $y = [int]($bounds.Top + $bounds.Height / 2)
            [VetviSmoke]::PointAt($window, $app.Id, $x, $y, $false)
            foreach ($down in @($true, $false)) {
                [VetviSmoke]::WheelAt($window, $app.Id, $x, $y, $down)
                Start-Sleep -Milliseconds $Delay
                $scrolled = Find-VetviRow $Id
                $still = Find-VetviRow $OtherId
                if (!$still -or $still.BoundingRectangle.Top -ne $other.BoundingRectangle.Top) {
                    throw "$Name scroll changed the other list."
                }
                if ($down) {
                    Save-VetviFrame "$Name-scrolled"
                    if ($scrolled -and $scrolled.BoundingRectangle.Top -eq $bounds.Top -and $scrolled.BoundingRectangle.Height -eq $bounds.Height) {
                        throw "$Name did not scroll. Use a smaller window."
                    }
                } elseif (!$scrolled -or $scrolled.BoundingRectangle.Top -ne $bounds.Top) {
                    throw "$Name did not return to the first row."
                }
            }
        } finally { [void][VetviSmoke]::SetThreadDpiAwarenessContext($previous) }
    }
    $trust = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, 'Trust and open')
    $until = [Diagnostics.Stopwatch]::StartNew()
    do {
        [void][VetviSmoke]::Check($window, $app.Id)
        $view = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $target = $view.FindFirst($scope, $trust)
        if ($target -and $target.Current.ProcessId -eq $app.Id) { break }
        Start-Sleep -Milliseconds 50
    } while ($until.Elapsed.TotalSeconds -lt 8)
    if (!$target -or $target.Current.ProcessId -ne $app.Id -or
        $repo -ne (Join-Path $out 'sweep')) { throw 'Expected a private trust dialog' }
    Invoke-VetviRow $target.Current -Click
    Start-Sleep -Milliseconds $OpenDelay
    $null = Wait-VetviRow 'workspace.branch' 'Current branch: main'
    $wip = Wait-VetviRow 'graph.wip' '*'
    Invoke-VetviRow $wip -Click -Body
    if ($BurstScenario -eq 'Five') {
        # Do not query UIA, wait for a frame, or synchronize with the writer
        # between clicks. The entries beneath this one hit target must advance.
        $csv = Join-Path $out 'five.csv'
        for ($round = 1; $round -le $FiveRounds; $round++) {
            foreach ($phase in @('staged', 'unstaged')) {
                $stage = $phase -eq 'staged'
                $anchor = if ($stage) { 'inspector.file.1' } else { 'inspector.file.4' }
                $expected = if ($stage) { 'Staged · 8 · *' } else { 'Unstaged · 5 · *' }
                $row = Wait-VetviRow $anchor 'Makefile'
                Invoke-VetviRow $row
                Start-Sleep -Milliseconds 80
                $timer = [Diagnostics.Stopwatch]::StartNew()
                for ($i = 0; $i -lt 5; $i++) {
                    $wait = $i * $IndexInterval - $timer.ElapsedMilliseconds
                    if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
                    $last = $timer.Elapsed.TotalMilliseconds
                    Invoke-VetviRow $row -Click
                }
                $final = Wait-VetviRow 'inspector.file.0' $expected
                $timer.Stop()
                [pscustomobject]@{ round = $round; phase = $phase; interval_ms = $IndexInterval
                    last_click_ms = $last; settled_ms = $timer.Elapsed.TotalMilliseconds
                    first_heading = $final.Name } | Export-Csv -NoTypeInformation -Append -LiteralPath $csv
                if ($round -eq 1) { Save-VetviFrame "five-$phase" }
                python -B $helper $phase $out --five
                if ($LASTEXITCODE) { throw "The five-click $phase check failed in round $round." }
            }
        }
        # Inspect the shareable report in the actual application. The Windows
        # test never replaces the user's clipboard.
        Invoke-VetviKey 75 -Ctrl
        [VetviSmoke]::Filter($window, $app.Id, 'Activity logs')
        Start-Sleep -Milliseconds $Delay
        Invoke-VetviKey 13
        Invoke-VetviRow (Wait-VetviRow 'activity.tab.3' 'Diagnostics') -Click -Body
        $null = Wait-VetviRow 'activity.copy' 'Copy report'
        Start-Sleep -Milliseconds $Delay
        Read-VetviAccessibility 'diagnostics' 'activity.copy' 'Copy report' -Present
        Save-VetviFrame 'diagnostics'
        python -B $helper report $out --five --rounds $FiveRounds --config $IndexConfig
        if ($LASTEXITCODE) { throw 'The diagnostic timeline did not account for the clicks.' }
        Write-Output $csv
        return
    }
    if ($BurstScenario -eq 'Preview') {
        $guide = Wait-VetviRow 'inspector.file.8' 'docs/guide.md'
        Invoke-VetviRow $guide -Click -Body
        $preview = Wait-VetviRow 'diff.right.1' '*Updated docs/guide.md*'
    }
    $row = Wait-VetviRow 'inspector.file.1' 'Cargo.lock'
    if ($BurstScenario -eq 'Overlap') {
        # The draft in the index is different from both HEAD and the disk.
        # Always target the row below the fixed Staged heading.
        $header = Wait-VetviRow 'inspector.unstage-all' 'Unstage all'
        $all = $view.FindAll($scope, [System.Windows.Automation.Condition]::TrueCondition)
        $entry = $all | Where-Object {
            $_.Current.AutomationId -like 'inspector.file.*' -and $_.Current.Name -eq 'version.txt' -and
            $_.Current.BoundingRectangle.Top -gt $header.BoundingRectangle.Bottom
        } | Select-Object -First 1
        if (!$entry) { throw 'The partially staged file is not visible.' }
        $anchor = $entry.Current.AutomationId
        Save-VetviFrame 'overlap-before'
        Invoke-VetviRow (Wait-VetviRow $anchor 'version.txt') -Click
        foreach ($phase in @('unstaged', 'undo', 'redo', 'restored')) {
            if ($phase -ne 'unstaged') {
                $key = if ($phase -eq 'redo') { 89 } else { 90 }
                [VetviSmoke]::Press($window, $app.Id, $key, 17)
            }
            if ($phase -in @('unstaged', 'redo')) {
                $null = Wait-VetviRow 'staged-heading' 'Staged · 0*'
                python -B $helper overlap $out --burst
            } else {
                $null = Wait-VetviRow $anchor 'version.txt'
                $null = Wait-VetviRow 'inspector.file.0' 'Unstaged · 12 · *'
                python -B $helper restored $out --burst
            }
            if ($LASTEXITCODE) { throw "Staged or working content changed after $phase" }
            if (Find-VetviRow 'confirmation.cancel') { throw "Unexpected confirmation for $phase" }
            Save-VetviFrame "overlap-$phase"
        }
        # Stage all must also save the unique draft. Undo from the status
        # bar restores just that draft, leaving every working file alone.
        Invoke-VetviRow (Wait-VetviRow 'inspector.stage-all' 'Stage all') -Click -Body
        $null = Wait-VetviRow 'inspector.file.0' 'Staged · 12 · *'
        python -B $helper burst $out --bulk
        if ($LASTEXITCODE) { throw 'Stage all missed a working edit.' }
        Save-VetviFrame 'overlap-bulk'
        Invoke-VetviRow (Wait-VetviRow 'status.restore' 'Undo') -Click -Body
        $null = Wait-VetviRow $anchor 'version.txt'
        $null = Wait-VetviRow 'status.restore' 'Redo'
        python -B $helper restored $out --burst
        if ($LASTEXITCODE) { throw 'Undo failed to restore the separate draft.' }
        Save-VetviFrame 'overlap-bulk-undo'
        return
    }
    if ($BurstScenario -eq 'Bulk') {
        foreach ($section in @('Unstaged', 'Staged')) {
            # Only one section is populated at a time, so it always starts
            # at logical row zero. Each header must fold its entire list.
            $header = Wait-VetviRow 'inspector.file.0' "$section · 12 · *"
            Invoke-VetviRow $header -Click -Body
            Start-Sleep -Milliseconds $Delay
            if (Find-VetviRow 'inspector.file.1') { throw "$section did not collapse" }
            Save-VetviFrame "$section-folded"
            Invoke-VetviRow (Wait-VetviRow 'inspector.file.0' "$section · 12 · *") -Click -Body
            $null = Wait-VetviRow 'inspector.file.1' 'Cargo.lock'
            $action = if ($section -eq 'Unstaged') { 'Stage' } else { 'Unstage' }
            $next = if ($section -eq 'Unstaged') { 'Staged' } else { 'Unstaged' }
            $button = Wait-VetviRow "inspector.$($action.ToLowerInvariant())-all" "$action all"
            Invoke-VetviRow $button -Click -Body
            $null = Wait-VetviRow 'inspector.file.0' "$next · 12 · *"
            Save-VetviFrame "$action-all"
            if ($next -eq 'Staged') {
                python -B $helper burst $out --bulk
                if ($LASTEXITCODE) { throw 'Stage all missed or changed a path.' }
            }
        }
        return
    }
    if ($BurstScenario -eq 'Current') {
        Invoke-VetviRow $row -Click -Body
        $null = Wait-VetviRow 'diff.left.1' '*Before Cargo.lock*'
    }
    if ($BurstScenario -eq 'Resize') {
        $divider = Wait-VetviRow 'inspector.staging-divider' 'Resize staging lists'
        $origin = $divider.BoundingRectangle
        $previous = [VetviSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
        try {
            [VetviSmoke]::DragDivider($window, $app.Id, [int]($origin.Left + $origin.Width / 2),
                [int]($origin.Top + $origin.Height / 2), 90)
        } finally { [void][VetviSmoke]::SetThreadDpiAwarenessContext($previous) }
        Start-Sleep -Milliseconds $Delay
        $moved = Wait-VetviRow 'inspector.staging-divider' 'Resize staging lists'
        if ([Math]::Abs(($moved.BoundingRectangle.Top - $origin.Top) - 90) -gt 3) {
            Save-VetviFrame 'unexpected-resize'
            throw "Expected a 90 px drag, got $($moved.BoundingRectangle.Top - $origin.Top)"
        }
    }
    if ($BurstScenario -eq 'Edit') {
        # A save between the second click and its writer turn must invalidate
        # that click, even if Git still reports the same porcelain status.
        $draft = Join-Path $repo 'Cargo.toml'
        if ((Get-Item -LiteralPath $draft).LinkType -or [IO.File]::ReadAllText($draft) -ne "Updated Cargo.toml`n") {
            throw 'Expected an untouched generated draft'
        }
        Invoke-VetviRow $row -Click
        $null = Wait-VetviRow 'inspector.file.0' 'Unstaged · 11 · *' -Pending
        Invoke-VetviRow $row -Click
        $null = Wait-VetviRow 'inspector.file.0' 'Unstaged · 10 · *' -Pending
        [IO.File]::AppendAllText($draft, "External save`n")
        $null = Wait-VetviRow 'inspector.file.0' 'Unstaged · 1[12] · *'
        Start-Sleep -Milliseconds $Delay
        Save-VetviFrame 'edit-interrupted'
        python -B $helper interrupted $out --burst
        if ($LASTEXITCODE) { throw 'A pending click overwrote or staged the external save.' }
        # Only undo the edit injected by this test in the new fixture.
        if ((Get-Item -LiteralPath $draft).LinkType -or [IO.File]::ReadAllText($draft) -ne "Updated Cargo.toml`nExternal save`n") {
            throw 'The generated draft changed again'
        }
        [IO.File]::WriteAllText($draft, "Updated Cargo.toml`n")
        Start-Sleep -Milliseconds $OpenDelay
        $initial = Wait-VetviRow 'inspector.file.0' 'Unstaged · 1[12] · *'
        if ($initial.Name.StartsWith('Unstaged · 11 · ')) {
            $all = $view.FindAll($scope, [System.Windows.Automation.Condition]::TrueCondition)
            $entry = $all | Where-Object { $_.Current.AutomationId -like 'inspector.file.*' -and $_.Current.Name -eq 'Cargo.lock' } |
                Select-Object -First 1
            if (!$entry) { throw 'Missing first staged file after external edit' }
            $firstStaged = Wait-VetviRow $entry.Current.AutomationId 'Cargo.lock'
            Invoke-VetviRow $firstStaged -Click
            $null = Wait-VetviRow 'inspector.file.0' 'Unstaged · 12 · *'
        }
        $row = Wait-VetviRow 'inspector.file.1' 'Cargo.lock'
    }
    $top = Wait-VetviRow 'inspector.file.0' 'Unstaged*'
    $button = Find-VetviRow 'inspector.unstage-all'
    Invoke-VetviRow $row
    Start-Sleep -Milliseconds $Delay
    Save-VetviFrame '01-burst'
    $csv = Join-Path $out 'burst.csv'
    $clicks = [Collections.Generic.List[object]]::new()
    foreach ($direction in @('stage', 'unstage')) {
        if ($direction -eq 'unstage') {
            $all = $view.FindAll($scope, [System.Windows.Automation.Condition]::TrueCondition)
            $item = $all | Where-Object { $_.Current.AutomationId -like 'inspector.file.*' -and $_.Current.Name -eq 'Cargo.lock' } |
                Select-Object -First 1
            if (!$item) { throw 'Missing first staged row' }
            $anchor = $item.Current.AutomationId
            if ($BurstScenario -eq 'Scroll') {
                Test-VetviScroll 'inspector.file.1' $anchor 'unstaged'
                Test-VetviScroll $anchor 'inspector.file.1' 'staged'
            }
            $row = Wait-VetviRow $anchor 'Cargo.lock'
            Invoke-VetviRow $row
            Start-Sleep -Milliseconds $Delay
            Save-VetviFrame '02-staged-burst'
        }
        $timer = [Diagnostics.Stopwatch]::StartNew()
        for ($i = 0; $i -lt 6; $i++) {
            $wait = $i * $IndexInterval - $timer.ElapsedMilliseconds
            if ($wait -gt 0) { Start-Sleep -Milliseconds $wait }
            $count = if ($direction -eq 'stage') { 11 - $i } else { 7 + $i }
            $pattern = "Unstaged · $count · *"
            $last = $timer.Elapsed.TotalMilliseconds
            if ($BurstScenario -eq 'Keys' -and $direction -eq 'stage') {
                [VetviSmoke]::Press($window, $app.Id, 83, 0)
            } else {
                Invoke-VetviRow $row -Click
            }
            # Keep the original hit target and cadence. Never wait for Git between clicks.
            do {
                $heading = Find-VetviRow 'inspector.file.0'
                if ($heading -and $heading.Name -like $pattern) { break }
                Start-Sleep -Milliseconds 4
            } while ($timer.Elapsed.TotalMilliseconds -lt ($i + 1) * $IndexInterval - 6)
            $feedback = if ($heading -and $heading.Name -like $pattern) { $timer.Elapsed.TotalMilliseconds - $last }
            $clicks.Add([pscustomobject]@{ action = $direction; click = $i + 1; sent_ms = $last
                feedback_ms = $feedback; expected = $count })
        }
        $clicks | Export-Csv -NoTypeInformation -LiteralPath (Join-Path $out 'clicks.csv')
        $final = Wait-VetviRow 'inspector.file.0' $pattern
        $timer.Stop()
        if ($BurstScenario -eq 'Preview') {
            $after = Wait-VetviRow 'diff.right.1' '*Updated docs/guide.md*'
            if ($after.BoundingRectangle.Top -ne $preview.BoundingRectangle.Top) {
                throw 'The open diff moved during staging.'
            }
        }
        if ($BurstScenario -eq 'Current') {
            $null = Wait-VetviRow 'diff.left.1' '*Before Cargo.lock*'
        }
        $lower = Find-VetviRow 'inspector.unstage-all'
        [pscustomobject]@{ action = $direction; clicks = 6; interval_ms = $IndexInterval
            last_click_ms = $last; settled_ms = $timer.Elapsed.TotalMilliseconds
            first_heading = $final.Name } | Export-Csv -NoTypeInformation -Append -LiteralPath $csv
        Save-VetviFrame "$direction-result"
        if (!$lower -or !$button -or $lower.BoundingRectangle.Top -ne $button.BoundingRectangle.Top -or
            $top.BoundingRectangle.Top -ne $final.BoundingRectangle.Top) {
            throw 'A group header moved or disappeared during the burst.'
        }
        if ($direction -eq 'stage') {
            python -B $helper burst $out
            if ($LASTEXITCODE) { throw 'Repeated Stage missed or changed a path.' }
        }
    }
    Write-Output $csv
}
