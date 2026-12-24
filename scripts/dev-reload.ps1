param(
    [Parameter(Mandatory = $true)]
    [string]$ProjectRoot
)

$ErrorActionPreference = 'Stop'
$ProjectRoot = (Resolve-Path -LiteralPath $ProjectRoot).Path
Set-Location -LiteralPath $ProjectRoot

$exe = Join-Path $ProjectRoot 'target\debug\razer-func-ctrl.exe'
$watchExt = @('.rs', '.toml', '.png', '.ico')

function Test-ReloadPath {
    param([string]$RelativePath)
    if ([string]::IsNullOrWhiteSpace($RelativePath)) { return $false }
    $rel = $RelativePath -replace '/', '\'
    if ($rel -like 'target\*' -or $rel -like '.git\*') { return $false }
    $name = [IO.Path]::GetFileName($rel)
    if ($name -in @('Cargo.toml', 'Cargo.lock', 'build.rs')) { return $true }
    if ($rel -like 'src\*' -or $rel -like 'assets\*') {
        return $watchExt -contains [IO.Path]::GetExtension($rel).ToLowerInvariant()
    }
    return $false
}

function Stop-App {
    Get-Process -Name 'razer-func-ctrl' -ErrorAction SilentlyContinue | ForEach-Object {
        try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch {}
    }
    $deadline = [datetime]::UtcNow.AddSeconds(4)
    while ([datetime]::UtcNow -lt $deadline) {
        if (-not (Get-Process -Name 'razer-func-ctrl' -ErrorAction SilentlyContinue)) { return }
        Start-Sleep -Milliseconds 150
    }
}

function Start-App {
    if (-not (Test-Path -LiteralPath $exe)) {
        Write-Host "Debug exe missing: $exe"
        return $false
    }
    Start-Process -FilePath $exe -WorkingDirectory $ProjectRoot | Out-Null
    return $true
}

function Invoke-Rebuild {
    Write-Host ''
    Write-Host 'Change detected. Rebuilding debug exe...'
    Stop-App
    & cargo build
    if ($LASTEXITCODE -ne 0) {
        Write-Host 'Rebuild failed. Fix the error and save again.'
        if (Test-Path -LiteralPath $exe) {
            Write-Host 'Relaunching the last good debug exe.'
            [void](Start-App)
        }
        return
    }
    if (Start-App) {
        Write-Host 'Razer Functional Control restarted with the new build.'
    }
}

$watcher = New-Object System.IO.FileSystemWatcher
$watcher.Path = $ProjectRoot
$watcher.IncludeSubdirectories = $true
$watcher.NotifyFilter = [IO.NotifyFilters]'FileName, LastWrite, DirectoryName, Size'
$watcher.EnableRaisingEvents = $true

Write-Host ''
Write-Host 'Dev mode: watching src\, assets\, Cargo.toml, Cargo.lock, and build.rs.'
Write-Host 'Save a source change and the app rebuilds and restarts.'
Write-Host 'Keep this window open. Close it or press Ctrl+C to stop watching.'
Write-Host ''

try {
    while ($true) {
        $change = $watcher.WaitForChanged([System.IO.WatcherChangeTypes]::All, 1000)
        if ($change.TimedOut) { continue }
        if (-not (Test-ReloadPath $change.Name)) { continue }

        $deadline = [datetime]::UtcNow.AddMilliseconds(700)
        while ([datetime]::UtcNow -lt $deadline) {
            $more = $watcher.WaitForChanged([System.IO.WatcherChangeTypes]::All, 200)
            if (-not $more.TimedOut -and (Test-ReloadPath $more.Name)) {
                $deadline = [datetime]::UtcNow.AddMilliseconds(700)
            }
        }

        Invoke-Rebuild
    }
}
finally {
    $watcher.EnableRaisingEvents = $false
    $watcher.Dispose()
}
