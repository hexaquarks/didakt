$ErrorActionPreference = 'Stop'
$app = Start-Process $env:DIDAKT_EXE -NoNewWindow -PassThru
try {
    $console = $Host.UI.RawUI
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while ([DateTime]::UtcNow -lt $deadline) {
        if ($app.HasExited) { throw "Didakt exited during startup" }

        $size = $console.WindowSize
        $area = New-Object System.Management.Automation.Host.Rectangle 0,0,($size.Width-1),($size.Height-1)
        $cells = $console.GetBufferContents($area)
        $characters = foreach ($cell in $cells) { $cell.Character }
        $screen = -join $characters
        if ($screen.Contains('Reading-order')) { exit 0 }
        Start-Sleep -Milliseconds 250
    }
    throw "Didakt never displayed text from the cached PDF"
} finally {
    if (!$app.HasExited) { $app.Kill() }
}
