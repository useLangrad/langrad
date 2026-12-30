# Installs, updates or removes Langrad for the current user on Windows.
#
#   install.ps1                         install, or update to the newest release
#   install.ps1 -Version 1.2.3          install this release
#   install.ps1 -From PLACE             take the release from a folder or an https address
#   install.ps1 -AddToPath              also add Langrad to your own PATH
#   install.ps1 -Uninstall              remove the program and keep your data
#   install.ps1 -Uninstall -DeleteData  also erase .langrad in your user folder
#
# The program goes to %LOCALAPPDATA%\Programs\Langrad\app. No administrator
# rights are needed. Works with Windows PowerShell 5.1 and newer.
param(
    [string]$From = "",
    [string]$Version = "",
    [switch]$AddToPath,
    [switch]$Uninstall,
    [switch]$DeleteData
)

# The public key that releases are checked with. It is put here when a release
# is made. Without it nothing is installed.
$Key = ""

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$Site = "https://github.com/useLangrad/langrad-app/releases"
$ListLimit = 65536
$ArchiveLimit = 1073741824

function Test-PlainVersion([string]$Text) {
    return $Text -cmatch '\A(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\z'
}

function Write-Plain([string]$Path, [string]$Text) {
    # Set-Content of PowerShell 5.1 would add a mark that other programs trip over.
    [IO.File]::WriteAllText($Path, $Text)
}

function Get-Part([string]$Name, [long]$Limit) {
    $to = Join-Path $Temp $Name
    try {
        if ($Run.Place -match '^https?://') {
            Invoke-WebRequest -UseBasicParsing -Uri "$($Run.Place)/$Name" -OutFile $to -TimeoutSec 600
        } else {
            Copy-Item -LiteralPath (Join-Path $Run.Place $Name) -Destination $to
        }
    } catch {
        return $false
    }
    return (Get-Item -LiteralPath $to).Length -le $Limit
}

function Test-Digest([string]$Path, [string]$Digest) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq $Digest
}

# Every file of the list is there with the right content.
function Test-Complete([string]$Folder) {
    $list = Join-Path $Folder "release.json"
    if (-not (Test-Path -LiteralPath $list)) { return $false }
    $files = @((Get-Content -Raw -LiteralPath $list | ConvertFrom-Json).files)
    if ($files.Count -eq 0) { return $false }
    foreach ($file in $files) {
        if (-not (Test-Digest (Join-Path (Join-Path $Folder "files") $file.path) $file.sha256)) { return $false }
    }
    return $true
}

function Test-Signature([string]$File, [string]$Signature) {
    $tool = Join-Path $env:SystemRoot "System32\OpenSSH\ssh-keygen.exe"
    if (-not (Test-Path -LiteralPath $tool)) {
        $found = Get-Command ssh-keygen.exe -ErrorAction SilentlyContinue
        if (-not $found) {
            throw "ssh-keygen is needed to check the release. Add 'OpenSSH Client' in Settings, System, Optional features, and start this again."
        }
        $tool = $found.Source
    }
    $signers = Join-Path $Temp "key"
    Write-Plain $signers "langrad-release ssh-ed25519 $Key`n"
    $words = "-Y verify -f `"$signers`" -I langrad-release -n langrad-release -s `"$Signature`""
    $run = Start-Process -FilePath $tool -ArgumentList $words -NoNewWindow -Wait -PassThru `
        -RedirectStandardInput $File `
        -RedirectStandardOutput (Join-Path $Temp "out") `
        -RedirectStandardError (Join-Path $Temp "err")
    return $run.ExitCode -eq 0
}

function Test-Starts([string]$Folder, [string]$Expected) {
    try { $said = (& (Join-Path $Folder "files\langrad.exe") --version) -join "`n" } catch { return $false }
    return ($LASTEXITCODE -eq 0) -and ($said -eq "langrad $Expected")
}

function Remove-Tree([string]$Path) {
    if ($Path.Length -le $Root.Length -or -not $Path.StartsWith("$Root\")) { throw "$Path is not inside $Root" }
    if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Recurse -Force }
}

# Removes only the link, never what it leads to.
function Remove-Current {
    $link = Join-Path $Root "current"
    $item = Get-Item -LiteralPath $link -Force -ErrorAction SilentlyContinue
    if (-not $item) { return }
    if (-not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "$link is not a link; move it away first" }
    [IO.Directory]::Delete($link)
}

function Set-Current([string]$Name) {
    Remove-Current
    New-Item -ItemType Junction -Path (Join-Path $Root "current") -Target (Join-Path $Root "versions\$Name\files") | Out-Null
}

function Add-Shortcut {
    $window = Join-Path $Root "current\langrad-window.exe"
    if (-not (Test-Path -LiteralPath $window)) { return }
    New-Item -ItemType Directory -Force -Path (Split-Path $Shortcut) | Out-Null
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
    $link.TargetPath = $window
    $link.Save()
}

function Set-OwnPath([bool]$Wanted) {
    $folder = Join-Path $Root "current"
    $old = [Environment]::GetEnvironmentVariable("Path", "User")
    $rest = @("$old".Split(";") | Where-Object { $_ -and $_ -ne $folder })
    if ($Wanted) { $rest += $folder }
    $new = $rest -join ";"
    if ($new -ne $old) { [Environment]::SetEnvironmentVariable("Path", $new, "User") }
}

function Enter-Lock {
    try {
        return [IO.File]::Open((Join-Path $Root ".lock"), "OpenOrCreate", "ReadWrite", "None")
    } catch [IO.IOException] {
        throw "another update is running"
    }
}

# What an interrupted run left behind is finished or removed.
function Repair-Root {
    $path = Join-Path $Root "state.json"
    $state = $null
    if (Test-Path -LiteralPath $path) {
        try { $state = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json } catch { $state = $null }
        if (-not $state -or -not (Test-PlainVersion $state.current) -or -not (Test-PlainVersion $state.newest)) {
            throw "$path is damaged. Run this script with -Uninstall and install again; your data stays."
        }
        if (Test-Path -LiteralPath (Join-Path $Root "versions\$($state.current)\files")) { Set-Current $state.current }
    } elseif (Get-Item -LiteralPath (Join-Path $Root "current") -Force -ErrorAction SilentlyContinue) {
        throw "$path is missing. Run this script with -Uninstall and install again; your data stays."
    }
    Remove-Tree (Join-Path $Root "versions\.incoming")
    foreach ($folder in @(Get-ChildItem -LiteralPath (Join-Path $Root "versions") -Directory)) {
        $kept = $state -and ($folder.Name -eq $state.current -or $folder.Name -eq $state.previous)
        if ((Test-PlainVersion $folder.Name) -and -not $kept) {
            # A program that still runs keeps its files; the next run removes them.
            try { Remove-Tree (Join-Path $Root "versions\$($folder.Name)") } catch { Write-Output "$($folder.FullName) is still in use and was kept for now." }
        }
    }
    $Run.State = $state
}

function Install-Langrad {
    if (-not $Key) {
        throw "this copy of the script has no release key, so it cannot check a release. Nothing was installed. Use the install.ps1 that belongs to a release, or build Langrad from its source."
    }
    if ($Version -and -not (Test-PlainVersion $Version)) { throw "$Version is not a version such as 1.2.3" }
    if ($env:PROCESSOR_ARCHITEW6432) { $chip = $env:PROCESSOR_ARCHITEW6432 } else { $chip = $env:PROCESSOR_ARCHITECTURE }
    # Windows on ARM runs programs made for x86_64.
    if ($chip -ne "AMD64" -and $chip -ne "ARM64") { throw "there is no release for a $chip processor" }
    $platform = "windows-x86_64"
    $Run.Place = $From
    if (-not $From) {
        if ($Version) { $Run.Place = "$Site/download/v$Version" } else { $Run.Place = "$Site/latest/download" }
    } elseif ($From -match '^http://' -and $From -notmatch '^http://(127\.0\.0\.1|localhost):') {
        throw "the address must start with https://"
    } elseif ($From -notmatch '^https?://') {
        if (-not (Test-Path -LiteralPath $From -PathType Container)) { throw "the folder given with -From does not exist" }
        $Run.Place = (Resolve-Path -LiteralPath $From).ProviderPath
    }
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $archive = "langrad-$platform.tar.gz"
    if (-not (Get-Part "langrad-files.txt" $ListLimit)) {
        throw "there is no signed release at $($Run.Place), or it cannot be reached. Nothing was installed. If the place needs a login, download the files yourself and use -From FOLDER."
    }
    if (-not (Get-Part "langrad-files.txt.sshsig" $ListLimit)) {
        throw "the release at $($Run.Place) is not signed. Nothing was installed."
    }
    $list = Join-Path $Temp "langrad-files.txt"
    if (-not (Test-Signature $list "$list.sshsig")) {
        throw "the signature is wrong; the release was not accepted. Nothing was installed."
    }
    $digest = ""
    foreach ($line in [IO.File]::ReadAllLines($list)) {
        if ($line -cmatch '\A([0-9a-f]{64})  (.+)\z' -and $Matches[2] -ceq $archive) { $digest = $Matches[1] }
    }
    if (-not $digest) { throw "this release has nothing for $platform" }
    Write-Output "Downloading $archive"
    if (-not (Get-Part $archive $ArchiveLimit)) { throw "$archive could not be downloaded completely. Nothing was installed." }
    $packed = Join-Path $Temp $archive
    if (-not (Test-Digest $packed $digest)) {
        throw "$archive is damaged or was changed; it was not accepted. Nothing was installed."
    }

    New-Item -ItemType Directory -Force -Path (Join-Path $Root "versions") | Out-Null
    $Run.Lock = Enter-Lock
    Repair-Root
    $state = $Run.State
    # Unpacked only after its digest was found right.
    $incoming = Join-Path $Root "versions\.incoming"
    New-Item -ItemType Directory -Path $incoming | Out-Null
    & (Join-Path $env:SystemRoot "System32\tar.exe") -xzf $packed -C $incoming
    if ($LASTEXITCODE -ne 0) { throw "$archive could not be unpacked; is the disk full?" }
    $manifest = Get-Content -Raw -LiteralPath (Join-Path $incoming "release.json") | ConvertFrom-Json
    $new = $manifest.version
    if (-not (Test-PlainVersion $new)) { throw "the release does not say which version it is" }
    if ($manifest.platform -cne $platform) { throw "the release is for $($manifest.platform), this is $platform. Nothing was installed." }
    if ($Version -and $Version -ne $new) { throw "asked for version $Version, but the release is $new" }
    if (-not (Test-Complete $incoming)) { throw "the files of the release do not match its list. Nothing was installed." }
    $folder = Join-Path $Root "versions\$new"

    $repair = $state -and $state.current -eq $new
    if ($repair -and (Test-Complete $folder)) {
        Remove-Tree $incoming
        Add-Shortcut
        if ($AddToPath) { Set-OwnPath $true }
        Write-Output "Langrad $new is already installed and complete."
        return
    }
    if ($state -and -not $repair) {
        if ([version]$new -lt [version]$state.current) { throw "version $new is older than the installed $($state.current). Nothing was changed." }
        if ([version]$new -lt [version]$state.newest) { throw "version $new is older than $($state.newest), which was installed before. Nothing was changed." }
    }
    if (-not (Test-Starts $incoming $new)) { throw "version $new does not start on this computer. Nothing was changed." }
    try { Remove-Tree $folder } catch { throw "files of Langrad $new are in use; close Langrad and start this again" }
    [IO.Directory]::Move($incoming, $folder)
    if (-not $repair) {
        $previous = $null
        $trial = "passed"
        $left = $null
        # The window goes back to the old version if the new one does not work.
        if ($state) { $previous = $state.current; $trial = "new"; $left = $state.left }
        $path = Join-Path $Root "state.json"
        $text = [ordered]@{ current = $new; previous = $previous; newest = $new; trial = $trial; left = $left } | ConvertTo-Json
        Write-Plain "$path.new" $text
        # This step decides: before it the old version counts, after it the new one.
        if (Test-Path -LiteralPath $path) {
            [IO.File]::Replace("$path.new", $path, [NullString]::Value)
        } else {
            [IO.File]::Move("$path.new", $path)
        }
    }
    Set-Current $new
    Add-Shortcut
    if ($AddToPath) { Set-OwnPath $true }
    if ($repair) { Write-Output "Langrad $new was damaged and has been repaired." }
    elseif ($state) { Write-Output "Langrad was updated from $($state.current) to $new." }
    else { Write-Output "Langrad $new is installed." }
    Write-Output "Start with: & '$(Join-Path $Root "current\langrad.exe")' doctor"
    if (-not $AddToPath) { Write-Output "To type only langrad, run this script again with -AddToPath." }
}

function Uninstall-Langrad {
    if (Test-Path -LiteralPath $Root) {
        $Run.Lock = Enter-Lock
        if (Test-Path -LiteralPath $Shortcut) { Remove-Item -LiteralPath $Shortcut -Force }
        Set-OwnPath $false
        $starts = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
        $line = (Get-ItemProperty -LiteralPath $starts -ErrorAction SilentlyContinue).Langrad
        if ($line -and $line.Contains("$Root\")) { Remove-ItemProperty -LiteralPath $starts -Name "Langrad" }
        Remove-Current
        try {
            Remove-Tree (Join-Path $Root "versions")
        } catch {
            throw "some files are in use; close Langrad and start this again"
        }
        Remove-Tree (Join-Path $Root "state.json")
        Remove-Tree (Join-Path $Root "state.json.new")
        $Run.Lock.Dispose()
        $Run.Lock = $null
        Remove-Tree (Join-Path $Root ".lock")
        # Not recursive, so files that are not ours keep the folder.
        try { [IO.Directory]::Delete($Root) } catch { Write-Output "$Root has other files in it, so the folder was kept." }
        Write-Output "Langrad was removed."
    } else {
        Write-Output "Langrad is not installed by this script."
    }
    $data = Join-Path $env:USERPROFILE ".langrad"
    $item = Get-Item -LiteralPath $data -Force -ErrorAction SilentlyContinue
    if ($item -and -not $DeleteData) {
        Write-Output "Your models, workers and chats are still in $data."
    } elseif ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "$data is a link to another place; your data was kept. Erase it yourself"
    } elseif ($item) {
        Remove-Item -LiteralPath $data -Recurse -Force
        Write-Output "Your data in $data was erased."
    }
    if ($env:LANGRAD_HOME) { Write-Output "Data in the folder you chose, $env:LANGRAD_HOME, was not touched." }
}

if ($env:OS -ne "Windows_NT") { throw "this script is for Windows; on macOS and Linux use install.sh" }
if (-not $env:LOCALAPPDATA -or -not $env:APPDATA -or -not $env:USERPROFILE) { throw "Windows did not say where your user folder is" }
if ($DeleteData -and -not $Uninstall) { throw "-DeleteData works only together with -Uninstall" }
$Root = Join-Path $env:LOCALAPPDATA "Programs\Langrad\app"
$Shortcut = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Langrad.lnk"
$Temp = Join-Path ([IO.Path]::GetTempPath()) "langrad-$([Guid]::NewGuid())"
# Shared by the functions above, also when this text is run without a file.
$Run = @{ Lock = $null; State = $null; Place = "" }
New-Item -ItemType Directory -Path $Temp | Out-Null
try {
    if ($Uninstall) { Uninstall-Langrad } else { Install-Langrad }
} finally {
    if ($Run.Lock) {
        Remove-Tree (Join-Path $Root "versions\.incoming")
        $Run.Lock.Dispose()
    }
    Remove-Item -LiteralPath $Temp -Recurse -Force -ErrorAction SilentlyContinue
}
