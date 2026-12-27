#requires -Version 7.2
# Open a dedicated fixture family through real second-instance activation.
param([Parameter(Mandatory)][string]$Output, [string]$Binary='target/release/gitik.exe')
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
& "$PSScriptRoot/smoke-ui.ps1" -CheckOnly | Out-Null
$exe=(Get-Item -LiteralPath $Binary).FullName
if(Test-Path -LiteralPath $Output){throw 'Choose a fresh output directory'}
$out=(New-Item -ItemType Directory -Path $Output).FullName
$private=(New-Item -ItemType Directory -Path (Join-Path $out 'home')).FullName
$state=Join-Path $out 'profile'
$fixture=(Get-Item -LiteralPath "$PSScriptRoot/../target/fixtures/session").FullName
$paths=foreach($group in 0..2){
    foreach($num in 0..9){
        $path=Join-Path $fixture ('group-{0}/client-{1:00}' -f $group,$num)
        if(!(Test-Path -LiteralPath "$path/.git/HEAD")){throw 'Generate the session fixture first'}
        $path
    }
}

function Start-SessionClient([string]$Repo) {
    $launch=[Diagnostics.ProcessStartInfo]::new($exe)
    $launch.UseShellExecute=$false
    $launch.WorkingDirectory=$out
    foreach ($arg in @('--profile',$state)){$launch.ArgumentList.Add($arg)}
    if ($Repo){$launch.ArgumentList.Add($Repo)}
    foreach($key in @($launch.Environment.Keys)){
        if($key -like 'GIT_*'){[void]$launch.Environment.Remove($key)}
    }
    foreach ($key in @('HOME','USERPROFILE','XDG_CONFIG_HOME')){$launch.Environment[$key]=$private}
    $launch.Environment['GIT_CONFIG_GLOBAL']=Join-Path $private 'empty'
    $launch.Environment['GIT_CONFIG_NOSYSTEM']='1'
    $launch.Environment['GIT_TERMINAL_PROMPT']='0'
    [Diagnostics.Process]::Start($launch)
}
function Wait-SessionWindow($App,[string]$Name){
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do{
        Start-Sleep -Milliseconds 100
        $App.Refresh()
        if($App.HasExited){throw 'Window owner exited prematurely'}
        if($App.MainWindowHandle -ne 0 -and (!$Name -or $App.MainWindowTitle.StartsWith($Name))){
            [void][GitikSmoke]::Check($App.MainWindowHandle,$App.Id)
            return $watch.ElapsedMilliseconds
        }
    }while($watch.ElapsedMilliseconds -lt 15000)
    throw "Expected window for $Name"
}
function Stop-SessionClient($App){
    if(!$App.HasExited){[void]$App.CloseMainWindow()}
    if(!$App.WaitForExit(8000) -or $App.ExitCode -ne 0){throw 'Gitik did not exit cleanly'}
}
$events=[Collections.Generic.List[object]]::new()
$hostApp=Start-SessionClient $paths[0]
try{
    [void](Wait-SessionWindow $hostApp '')
    Start-Sleep -Milliseconds 800
    for($i=0;$i -lt 30;$i++){
        if($i){
            $child=Start-SessionClient $paths[$i]
            if(!$child.WaitForExit(5000) -or $child.ExitCode -ne 0){throw 'Second instance failed to forward the request'}
            $child.Dispose()
            Start-Sleep -Milliseconds 430
        }
        [GitikSmoke]::Press($hostApp.MainWindowHandle,$hostApp.Id,13,17)
        $wait=Wait-SessionWindow $hostApp (Split-Path -Leaf $paths[$i])
        $events.Add(@($i,$wait,$hostApp.WorkingSet64))
    }
    Start-Sleep -Seconds 3
}finally{Stop-SessionClient $hostApp}
$watch=[Diagnostics.Stopwatch]::StartNew()
$hostApp=Start-SessionClient ''
try{
    [void](Wait-SessionWindow $hostApp 'client-09')
    $elapsed=$watch.ElapsedMilliseconds
    Start-Sleep -Seconds 3
    $hostApp.Refresh()
    $memory=$hostApp.WorkingSet64
}finally{Stop-SessionClient $hostApp}
$active=python -c "import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('select count(distinct path) from repos where active=1').fetchone()[0])" (Join-Path $state 'profile.sqlite3')
if($LASTEXITCODE -ne 0 -or $active -ne '30'){throw 'Stored session did not contain all 30 repositories'}
$result=[ordered]@{sha256=(Get-FileHash $exe).Hash; active=[int]$active; title_on_restore='client-09'; ms_to_title=$elapsed; restored_app_bytes=$memory; cols=@('index','ms_after_trust','app_bytes'); samples=$events}
$result | ConvertTo-Json -Depth 5 |Set-Content -LiteralPath (Join-Path $out 'session.json')
Write-Output "Verified $active active repositories. Restored title after $elapsed ms."
