# Prepare the exact GStreamer library sources without modifying an installed SDK.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
if (![IO.Path]::IsPathFullyQualified($Destination) -or (Test-Path -LiteralPath $Destination)) {
    throw 'Choose a new, absolute source directory.'
}
$target = [IO.Path]::GetFullPath($Destination)
$revision = 'e6ee9e63e033b9c8e343ba0bdfa7590ef81449ee'
$patch = Join-Path $PSScriptRoot 'gstreamer-mse.patch'
if (!(Test-Path -LiteralPath $patch -PathType Leaf)) { throw 'Missing GStreamer patch.' }
git -c core.longpaths=true -c core.autocrlf=false clone --no-tags --depth 1 --single-branch --branch 1.26.11 --filter=blob:none --sparse https://github.com/GStreamer/gstreamer.git $target
if ($LASTEXITCODE) { throw 'Could not retrieve GStreamer 1.26.11.' }
if ((git -C $target rev-parse HEAD) -ne $revision) { throw 'Unexpected GStreamer revision.' }
git -C $target config core.longpaths true
git -C $target config core.autocrlf false
git -C $target sparse-checkout set subprojects/gst-plugins-bad/gst-libs/gst/mse subprojects/gst-plugins-bad/gst/mse
if ($LASTEXITCODE) { throw 'Could not check out the required GStreamer source.' }
git -C $target apply --check --index $patch
if ($LASTEXITCODE) { throw 'Patch does not match GStreamer 1.26.11.' }
git -C $target apply --index $patch
if ($LASTEXITCODE) { throw 'Could not apply the WebRust2 GStreamer modifications.' }
Write-Host "Prepared GStreamer $revision for WebRust2"
