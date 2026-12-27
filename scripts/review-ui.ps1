#requires -Version 7.2
# Prove that a branch comparison survives a normal application restart.
param([Parameter(Mandatory)][string]$Output,[string]$Binary='target/release/gitik.exe',
      [ValidateRange(300,8000)][int]$Delay=1400)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
& "$PSScriptRoot/smoke-ui.ps1" -CheckOnly | Out-Null
. "$PSScriptRoot/ui-ready.ps1"
$exe=(Get-Item -LiteralPath $Binary).FullName
$out=(New-Item -ItemType Directory -Path $Output).FullName
$state=Join-Path $out 'profile'
$private=(New-Item -ItemType Directory -Path (Join-Path $out 'home')).FullName
$demo=(Get-Item -LiteralPath "$PSScriptRoot/../target/fixtures/demo").FullName
if((Get-Item -LiteralPath $demo).LinkType -or (Get-Item -LiteralPath "$demo/.git" -Force).LinkType){throw 'Unexpected fixture link'}
python -B "$PSScriptRoot/ui_fixture.py" before $out --theme dark
if ($LASTEXITCODE -ne 0){throw 'Prepare the demo fixture before testing.'}

function Send-ReviewKey([int]$Code,[int]$Modifier=0){
    [GitikSmoke]::Press($app.MainWindowHandle,$app.Id,$Code,$Modifier)
    Start-Sleep -Milliseconds $Delay
}
function Save-ReviewFrame([string]$Name,[string]$Check){
    $hwnd=$app.MainWindowHandle
    [void][GitikSmoke]::Check($hwnd,$app.Id)
    $old=[GitikSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try{
        $rect=[GitikSmoke+Rect]::new()
        if(![GitikSmoke]::GetClientRect($hwnd,[ref]$rect)){throw 'No client rectangle'}
        $img=[Drawing.Bitmap]::new($rect.right,$rect.bottom)
        try{
            $timer=[Diagnostics.Stopwatch]::StartNew()
            do {
                $g=[Drawing.Graphics]::FromImage($img)
                try{
                    $dc=$g.GetHdc()
                    try{
                        [void][GitikSmoke]::Check($hwnd,$app.Id)
                        if(![GitikSmoke]::PrintWindow($hwnd,$dc,3)){throw 'Unable to read test client'}
                    }finally{$g.ReleaseHdc($dc)}
                }finally{$g.Dispose()}
                $ready = Test-GitikDemoFrame $img $Check
                if ($Check -eq 'compare') { $ready = $ready -and (Test-GitikDemoFrame $img graph) }
                if (!$ready) { Start-Sleep -Milliseconds 180 }
            } while (!$ready -and $timer.Elapsed.TotalSeconds -lt 30)
            $img.Save((Join-Path $out "$Name.png"),[Drawing.Imaging.ImageFormat]::Png)
            if (!$ready) { throw "Timed out waiting for $Name" }
        }finally{$img.Dispose()}
    }finally{[void][GitikSmoke]::SetThreadDpiAwarenessContext($old)}
}
function Invoke-ReviewSession([bool]$First){
    $start=[Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute=$false
    $start.WorkingDirectory=$out
    $start.ArgumentList.Add('--profile')
    $start.ArgumentList.Add($state)
    if($First){$start.ArgumentList.Add($demo)}
    foreach($k in @($start.Environment.Keys)){
        if($k -like 'GIT_*'){[void]$start.Environment.Remove($k)}
    }
    foreach($k in @('HOME','USERPROFILE','XDG_CONFIG_HOME')){$start.Environment[$k]=$private}
    $start.Environment['GIT_CONFIG_GLOBAL']=Join-Path $private 'empty'
    $start.Environment['GIT_CONFIG_NOSYSTEM']='1'
    $start.Environment['GIT_ALLOW_PROTOCOL']='file'
    $start.Environment['GIT_NO_LAZY_FETCH']='1'
    $start.Environment['GIT_TERMINAL_PROMPT']='0'
    $app=[Diagnostics.Process]::Start($start)
    try{
        $deadline=[DateTime]::UtcNow.AddSeconds(30)
        do{
            Start-Sleep -Milliseconds 150
            $app.Refresh()
            if($app.HasExited -or [DateTime]::UtcNow -gt $deadline){throw 'Gitik window unavailable'}
        }while($app.MainWindowHandle -eq 0)
        [void][GitikSmoke]::Check($app.MainWindowHandle,$app.Id)
        if(![GitikSmoke]::SetWindowPos($app.MainWindowHandle,[IntPtr]::Zero,0,0,1350,840,22)){throw 'Cannot size window'}
        Start-Sleep -Seconds 2
        if($First){
            Send-ReviewKey 13 17
            Save-ReviewFrame 'graph' graph
            Send-ReviewKey 40
            Send-ReviewKey 187
            Save-ReviewFrame 'compare' compare
            Send-ReviewKey 13
            Send-ReviewKey 13
            Save-ReviewFrame 'first-file' first
            Send-ReviewKey 32
            Save-ReviewFrame 'second-file' second
            Send-ReviewKey 40
            Send-ReviewKey 39
            Save-ReviewFrame 'before-restart' cursor
        }else{
            Save-ReviewFrame 'after-restart' cursor
        }
    }finally{
        if(!$app.HasExited){[void]$app.CloseMainWindow()}
        if(!$app.WaitForExit(8000) -or $app.ExitCode -ne 0){throw 'Gitik did not exit cleanly'}
        $app.Dispose()
    }
    $check=@'
import sqlite3,sys,json,pathlib
with sqlite3.connect(pathlib.Path(sys.argv[1]).as_uri()+'?mode=ro',uri=True) as db:
    v=dict(db.execute('select k,v from prefs'))
    marks=[m for k,x in v.items() if k.startswith('marks/') for m in x.splitlines()]
    review=next(x for k,x in v.items() if k.startswith('resume/')).split(chr(0))
    print(json.dumps(dict(marked=marks,review=review)))
'@
    $actual=python -c $check (Join-Path $state 'profile.sqlite3')
    if($LASTEXITCODE -ne 0){throw 'Could not read review state'}
    return $actual
}
$before=Invoke-ReviewSession $true
$before | Set-Content -LiteralPath "$out/review-before.json"
$after=Invoke-ReviewSession $false
$after | Set-Content -LiteralPath "$out/review-after.json"
python -B "$PSScriptRoot/ui_fixture.py" after $out
if ($LASTEXITCODE -ne 0){throw 'The repository changed during review.'}
$stored=$after | ConvertFrom-Json
if ($before -ne $after -or $stored.marked.Count -ne 1 -or
    $stored.review[0] -ne 'branch' -or $stored.review[-3] -ne 'true' -or
    $stored.review[-2] -ne 'true' -or $stored.review[-1] -ne '1' -or
    $stored.marked[0] -eq $stored.review[-4]){throw 'Comparison, mark, selected file, side or position mismatch.'}
[ordered]@{sha256=(Get-FileHash $exe).Hash;review=$stored;verified=$true} |
    ConvertTo-Json -Depth 6 |Set-Content -LiteralPath "$out/review.json"
Write-Output 'Restored comparison, mark, second file, right side and line cursor without changing the demo.'
