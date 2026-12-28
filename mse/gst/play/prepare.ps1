#requires -Version 7.3
[CmdletBinding()]
param([Parameter(Mandatory)] [string] $Destination)

$ErrorActionPreference = 'Stop'
if (-not [IO.Path]::IsPathFullyQualified($Destination) -or (Test-Path -LiteralPath $Destination)) {
    throw 'Choose a new, absolute source directory.'
}
$revision = 'e6ee9e63e033b9c8e343ba0bdfa7590ef81449ee'
$target = [IO.Path]::GetFullPath($Destination)
$patch = Join-Path $PSScriptRoot 'gstplay-dispose.patch'
$playPath = 'subprojects/gst-plugins-bad/gst-libs/gst/play'
git -c core.longpaths=true -c core.autocrlf=false clone --no-tags --depth 1 --single-branch --branch 1.26.11 --filter=blob:none --sparse https://github.com/GStreamer/gstreamer.git $target
if ($LASTEXITCODE -ne 0 -or (git -C $target rev-parse HEAD) -ne $revision) {
    throw 'Could not retrieve the pinned GStreamer 1.26.11 revision.'
}
git -C $target config core.longpaths true
git -C $target config core.autocrlf false
git -C $target sparse-checkout set $playPath
if ($LASTEXITCODE -ne 0) {
    throw 'Could not check out the GstPlay library source.'
}
git -C $target apply --index $patch
if ($LASTEXITCODE -ne 0) {
    throw 'The GstPlay disposal backport did not apply to GStreamer 1.26.11.'
}
Write-Host "Prepared GstPlay at GStreamer $revision"
