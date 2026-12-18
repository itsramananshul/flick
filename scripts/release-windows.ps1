<#
.SYNOPSIS
  Build Flick for Windows and put it on the GitHub release v<ver>.

.DESCRIPTION
  1. desktop\clients\windows\packaging\build-msi.ps1 -StageOnly: the client,
     the updater and the bundled brain in packaging\out\stage, stamped with
     <ver>.
  2. Zips the stage to Flick-windows-<ver>.zip: everything the app needs,
     so a downloaded zip runs on its own. The same file is uploaded as
     Flick-windows.zip too: the download links on the front page point to
     releases/latest/download/Flick-windows.zip, which never changes. The
     updaters only look for the name with the version.
  3. SHA256SUMS.txt: the release's existing file (the Mac line stays), with
     this zip's two lines added or replaced.
  4. gh release upload --clobber, creating release v<ver> first when the Mac
     side has not. Not a draft, not a prerelease: the in-app updater offers
     it at once.

  Needs gh, signed in with write access to the repository. No GitHub Actions.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 0.2.1 -HostPython desktop\.venv\Scripts\python.exe
#>
param(
  [Parameter(Mandatory = $true, Position = 0)]
  [ValidatePattern('^v?\d+\.\d+\.\d+$')] [string] $Version,
  # A full Python 3.13 that runs pip (build-msi.ps1 -HostPython).
  [string] $HostPython = "python",
  [string] $Repo = "itsramananshul/flick"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Version = $Version.TrimStart("v")
$Tag = "v$Version"
$Root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
$Packaging = Join-Path $Root "desktop\clients\windows\packaging"
$Out = Join-Path $Packaging "out"
$Stage = Join-Path $Out "stage"
$ZipName = "Flick-windows-$Version.zip"
$Zip = Join-Path $Out $ZipName
$FixedName = "Flick-windows.zip"
$Fixed = Join-Path $Out $FixedName
$SumsName = "SHA256SUMS.txt"
$Tar = Join-Path $env:SystemRoot "System32\tar.exe"

# Run a native command for its exit code only. Windows PowerShell 5.1 turns
# a native command's stderr into a terminating error under "Stop".
function Test-Native([scriptblock] $Command) {
  $Previous = $ErrorActionPreference
  $ErrorActionPreference = "Continue"
  try { & $Command 2>&1 | Out-Null } finally { $ErrorActionPreference = $Previous }
  return ($LASTEXITCODE -eq 0)
}

# gh with its arguments; its output back as text, a failure throws.
function Invoke-Gh {
  $Previous = $ErrorActionPreference
  $ErrorActionPreference = "Continue"
  try {
    $Output = & gh @args 2>&1
  } finally { $ErrorActionPreference = $Previous }
  $Text = @($Output | ForEach-Object { "$_" })
  if ($LASTEXITCODE -ne 0) { throw ("gh " + ($args -join " ") + " failed: " + ($Text -join " ")) }
  return $Text
}

$VersionFile = Join-Path $Root "VERSION"
if (Test-Path -LiteralPath $VersionFile) {
  $FileVersion = (Get-Content -Raw -LiteralPath $VersionFile).Trim()
  if ($FileVersion -ne $Version) { throw "VERSION says $FileVersion, not ${Version}: build the commit of the release" }
}

if (-not (Test-Native { gh auth status })) { throw "gh is not signed in (gh auth login)" }

# The tag, when it is there, must be the source of this version: its VERSION
# file says so. (0.2.7's tag was made on the commit before the release.)
if (Test-Native { gh api "repos/$Repo/git/ref/tags/$Tag" }) {
  $TagVersion = ((Invoke-Gh api "repos/$Repo/contents/VERSION?ref=$Tag" -H "Accept: application/vnd.github.raw") -join "").Trim()
  if ($TagVersion -ne $Version) { throw "tag $Tag holds VERSION $TagVersion, not ${Version}: the tag is on the wrong commit" }
}
$Head = (& git -C $Root rev-parse HEAD).Trim()

Write-Host "1/4 build Flick $Version (stage only)"
& (Join-Path $Packaging "build-msi.ps1") -Version $Version -HostPython $HostPython -StageOnly
foreach ($Need in @("bin\flick-windows-app.exe", "bin\flick-updater.exe", "brain")) {
  if (-not (Test-Path -LiteralPath (Join-Path $Stage $Need))) { throw "the stage has no $Need" }
}

Write-Host "2/4 $ZipName"
if (Test-Path -LiteralPath $Zip) { Remove-Item -LiteralPath $Zip -Force }
# The stage's own top-level entries, so the zip has bin\, brain\ ... at its root.
$Entries = @(Get-ChildItem -LiteralPath $Stage -Force | ForEach-Object { $_.Name })
& $Tar -a -c -f $Zip -C $Stage @Entries
if ($LASTEXITCODE -ne 0) { throw "tar could not make $ZipName" }
$Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Zip).Hash.ToLowerInvariant()
Write-Host "sha256 $Hash"
Copy-Item -LiteralPath $Zip -Destination $Fixed -Force

Write-Host "3/4 release $Tag and $SumsName"
$Work = Join-Path ([IO.Path]::GetTempPath()) ("flick-release-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Work | Out-Null
try {
  if (-not (Test-Native { gh release view $Tag --repo $Repo })) {
    Write-Host "creating release $Tag"
    Invoke-Gh release create $Tag --repo $Repo --title "Flick $Version" --notes "Flick $Version." --latest --target $Head | Write-Host
  }

  # Add this zip's two lines to the release's sums, keeping every other line.
  function Write-Sums {
    $Sums = Join-Path $Work $SumsName
    if (Test-Path -LiteralPath $Sums) { Remove-Item -LiteralPath $Sums -Force }
    $Listed = @(Invoke-Gh release view $Tag --repo $Repo --json assets --jq ".assets[].name")
    if ($Listed -contains $SumsName) {
      Invoke-Gh release download $Tag --repo $Repo --pattern $SumsName --dir $Work --clobber | Out-Null
    }
    $Lines = @()
    if (Test-Path -LiteralPath $Sums) {
      $Lines = @(Get-Content -LiteralPath $Sums | Where-Object { $_.Trim() -and ($_ -notmatch ("\s\*?(" + [Regex]::Escape($ZipName) + "|" + [Regex]::Escape($FixedName) + ")$")) })
    }
    $Lines += "$Hash  $ZipName"
    $Lines += "$Hash  $FixedName"
    # LF line endings, no BOM, like sha256sum.
    [IO.File]::WriteAllText($Sums, (($Lines -join "`n") + "`n"), (New-Object Text.UTF8Encoding($false)))
    return $Sums
  }

  Write-Host "4/4 upload"
  $Sums = Write-Sums
  Invoke-Gh release upload $Tag $Zip $Fixed $Sums --repo $Repo --clobber | Write-Host

  # The Mac side may have replaced the sums at the same moment: check ours
  # is there, and add it once more if not.
  $Check = Join-Path $Work "check"
  New-Item -ItemType Directory -Path $Check | Out-Null
  Invoke-Gh release download $Tag --repo $Repo --pattern $SumsName --dir $Check --clobber | Out-Null
  $Text = Get-Content -Raw -LiteralPath (Join-Path $Check $SumsName)
  if (($Text -notmatch [Regex]::Escape("$Hash  $ZipName")) -or ($Text -notmatch [Regex]::Escape("$Hash  $FixedName"))) {
    Write-Host "$SumsName changed during the upload; adding this zip's lines again"
    $Sums = Write-Sums
    Invoke-Gh release upload $Tag $Sums --repo $Repo --clobber | Write-Host
  }
} finally {
  Remove-Item -LiteralPath $Work -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "released $ZipName and $FixedName on $Repo $Tag"
