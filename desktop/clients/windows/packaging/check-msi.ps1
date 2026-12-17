<#
.SYNOPSIS
  Install the built Flick MSI, check what a user sees, then remove it.

.DESCRIPTION
  For a throwaway Windows machine (the msi CI job), run as the installing user. It
  installs the MSI silently and checks:
  - Apps and features lists Flick (an uninstall entry named Flick, with
    its version and the uninstall command);
  - the Start menu entry "Flick" points at the tray app in the install folder;
  - the installed files are there, and the installed brain imports, with the
    parts of pywin32 that mcp uses;
  - bin\ is on the user PATH, and flick-brain.cmd and flick-windows.exe
    found by name there are the installed ones;
  - removing it takes away the entry, the Start menu entry, the folder and the
    PATH entry.
  Both msiexec logs are written next to the MSI.

.EXAMPLE
  pwsh clients/windows/packaging/check-msi.ps1 -Msi clients/windows/packaging/out/Flick-0.2.0-x64.msi
#>
param(
  [Parameter(Mandatory = $true)] [string] $Msi,
  # Default: the version in the file name build-msi.ps1 gives it.
  [string] $Version = "",
  # Inspect MSI tables only. Never execute the package.
  [switch] $InspectOnly
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Msi = (Resolve-Path -LiteralPath $Msi).Path
if (-not $Version) {
  if ((Split-Path -Leaf $Msi) -notmatch '^Flick-(\d+\.\d+\.\d+)-x64\.msi$') { throw "pass -Version: no version in the file name $Msi" }
  $Version = $Matches[1]
}
if ($InspectOnly) {
  $Installer = New-Object -ComObject WindowsInstaller.Installer
  $Database = $Installer.OpenDatabase($Msi, 0)
  function Read-MsiColumn([string]$Query) {
    $View = $Database.OpenView($Query)
    [void]$View.Execute()
    try {
      while ($Record = $View.Fetch()) { $Record.StringData(1) }
    } finally { [void]$View.Close() }
  }
  if ((Read-MsiColumn "SELECT Value FROM Property WHERE Property='ProductVersion'") -ne $Version) { throw "Wrong version" }
  if (Read-MsiColumn "SELECT Value FROM Property WHERE Property='ALLUSERS'") { throw "Not per-user" }
  if ((Read-MsiColumn "SELECT Directory_Parent FROM Directory WHERE Directory='INSTALLFOLDER'") -ne 'LocalAppDataFolder') { throw "Wrong location" }
  if ((Read-MsiColumn "SELECT Target FROM Shortcut WHERE Shortcut='FlickStart' AND Directory_='ProgramMenuFolder'") -ne '[INSTALLFOLDER]bin\flick-windows-app.exe') { throw "Wrong shortcut" }
  $Files = @(Read-MsiColumn "SELECT FileName FROM File" | ForEach-Object { ($_ -split '\|')[-1] })
  foreach ($Name in 'flick-windows.exe','flick-windows-app.exe','flick.ico','pointer.ico','python.exe','win32security.pyd','flick-brain.cmd','LICENSE.txt') {
    if ($Files -notcontains $Name) { throw "MSI missing $Name" }
  }
  if ((Read-MsiColumn "SELECT Name FROM Environment WHERE Environment='FlickPath'") -notmatch '^[=+-]+PATH$') { throw "Expected per-user PATH" }
  Write-Host "Read-only MSI check: PASS ($($Files.Count) files, per-user, Start menu, app and brain)"
  return
}
$Logs = Split-Path -Parent $Msi
$InstallDir = Join-Path $env:LOCALAPPDATA "Flick"
$Shortcut = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Flick.lnk"
$UninstallKeys = @(
  "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*",
  "HKCU:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
)

function Get-AppsEntry {
  @(Get-ItemProperty -Path $UninstallKeys -ErrorAction SilentlyContinue |
    Where-Object { $_.PSObject.Properties["DisplayName"] -and $_.DisplayName -ceq "Flick" })
}

function Invoke-Msiexec([string[]] $Arguments) {
  $p = Start-Process -FilePath "msiexec.exe" -ArgumentList $Arguments -Wait -PassThru
  # 3010: done, a restart is needed to finish; 1641: done, a restart was started.
  if ($p.ExitCode -notin @(0, 3010, 1641)) { throw "msiexec $($Arguments -join ' ') exited with $($p.ExitCode)" }
}

if (Get-AppsEntry) { throw "Flick is already installed on this machine; this check needs a clean one" }

Write-Host "install"
Invoke-Msiexec @("/i", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'install.log')`"")

$Entry = @(Get-AppsEntry)
if ($Entry.Count -ne 1) { throw "Apps and features: expected one Flick entry, found $($Entry.Count)" }
$Entry = $Entry[0]
if ($Entry.DisplayVersion -ne $Version) { throw "Apps and features: version $($Entry.DisplayVersion), expected $Version" }
if ($Entry.Publisher -ne "Flick") { throw "Apps and features: publisher '$($Entry.Publisher)'" }
if (-not ($Entry.UninstallString -match "MsiExec\.exe")) { throw "Apps and features: no uninstall command ($($Entry.UninstallString))" }
Write-Host "Apps and features: $($Entry.DisplayName) $($Entry.DisplayVersion)"

foreach ($f in @("flick.cmd", "flick-brain.cmd", "bin\flick-brain.cmd", "bin\flick-windows.exe", "bin\flick-windows-app.exe", "brain\python\python.exe", "LICENSE.txt")) {
  if (-not (Test-Path -LiteralPath (Join-Path $InstallDir $f))) { throw "missing after install: $f" }
}

# What a user types in a new CMD window finds both commands on PATH (public
# #1105: flick-brain.cmd was only in the install folder, not on PATH). A new
# terminal reads PATH from the registry; this process still has the old one.
# The installer adds bin\ to the user PATH (System="no"), and the
# uninstall takes it away again (public #1131).
function Get-UserPathEntries {
  @(([Environment]::GetEnvironmentVariable("Path", "User") + "") -split ";" |
    Where-Object { $_ } | ForEach-Object { $_.TrimEnd("\") })
}
$BinDir = Join-Path $InstallDir "bin"
if ((Get-UserPathEntries) -notcontains $BinDir) { throw "user PATH is missing $BinDir" }
# cmd.exe and where.exe look in the current folder before PATH: run from one
# with no launcher in it, so only the installed copy can answer (public #1131).
Push-Location -LiteralPath $env:TEMP
$OldPath = $env:Path
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")
try {
  foreach ($Name in @("flick-brain.cmd", "flick-windows.exe")) {
    $Found = @(& where.exe $Name 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $Found) { throw "$Name is not on PATH after install" }
    $Want = Join-Path $BinDir $Name
    if ($Found[0].Trim() -ne $Want) { throw "$Name resolves to '$($Found[0])', expected '$Want'" }
    Write-Host "on PATH: $Name -> $($Found[0])"
  }
  # By name, through the bin\ launcher, to the brain: it answers --help.
  $Help = & cmd.exe /d /c "flick-brain.cmd --help" | Out-String
  if ($LASTEXITCODE -ne 0 -or $Help -notmatch "usage") { throw "flick-brain.cmd --help by name failed: $Help" }
  Write-Host "flick-brain.cmd by name: starts the brain"
} finally {
  $env:Path = $OldPath
  Pop-Location
}
# The launchers keep CRLF line ends (cmd can miss a goto label in LF-only files).
$Launcher = [IO.File]::ReadAllText((Join-Path $InstallDir "flick.cmd"))
if ($Launcher -match "[^\r]`n") { throw "flick.cmd was installed with LF-only line ends" }

if (-not (Test-Path -LiteralPath $Shortcut)) { throw "no Start menu entry at $Shortcut" }
$Link = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
$Want = Join-Path $InstallDir "bin\flick-windows-app.exe"
if ($Link.TargetPath -ne $Want) { throw "the Start menu entry points at '$($Link.TargetPath)', expected '$Want'" }
Write-Host "Start menu: Flick -> $($Link.TargetPath)"

$Python = Join-Path $InstallDir "brain\python\python.exe"
& $Python -I -B -c "import flick.cli, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities; print('installed brain imports')"
if ($LASTEXITCODE -ne 0) { throw "the installed brain does not import" }

Write-Host "uninstall"
Invoke-Msiexec @("/x", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'uninstall.log')`"")
if (Get-AppsEntry) { throw "Apps and features still lists Flick after uninstall" }
if (Test-Path -LiteralPath $Shortcut) { throw "the Start menu entry is still there after uninstall" }
if (Test-Path -LiteralPath $InstallDir) { throw "$InstallDir is still there after uninstall" }
if ((Get-UserPathEntries) -contains $BinDir) { throw "user PATH still has $BinDir after uninstall" }
Write-Host "install check: PASS"
