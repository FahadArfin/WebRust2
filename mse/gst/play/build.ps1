#requires -Version 7.3
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Sdk,
    [Parameter(Mandatory)] [string] $Source,
    [Parameter(Mandatory)] [string] $Output
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandArgumentPassing = 'Standard'

foreach ($path in @($Sdk, $Source, $Output)) {
    if (-not [IO.Path]::IsPathFullyQualified($path)) {
        throw "SDK, source, and output paths must be absolute: $path"
    }
}
$Sdk = (Resolve-Path -LiteralPath $Sdk).ProviderPath
$Source = (Resolve-Path -LiteralPath $Source).ProviderPath
$Output = [IO.Path]::GetFullPath($Output)
foreach ($inputDirectory in @($Sdk, $Source)) {
    $relativeOutput = [IO.Path]::GetRelativePath($inputDirectory, $Output)
    if (-not [IO.Path]::IsPathRooted($relativeOutput) -and
        $relativeOutput -ne '..' -and -not $relativeOutput.StartsWith('..\')) {
        throw "Output must be outside the source tree and SDK: $Output"
    }
}
if ((Test-Path -LiteralPath $Output) -and
    (-not (Test-Path -LiteralPath $Output -PathType Container) -or
        (Get-ChildItem -LiteralPath $Output -Force | Select-Object -First 1))) {
    throw "Output must be a fresh directory: $Output"
}

if ($env:VSCMD_ARG_TGT_ARCH -ne 'x64') {
    throw 'Use an x64 Visual Studio Developer PowerShell with clang-cl and lld-link on PATH.'
}
$clang = (Get-Command clang-cl.exe -CommandType Application | Select-Object -First 1).Source
$null = Get-Command lld-link.exe -CommandType Application
$dumpbin = (Get-Command dumpbin.exe -CommandType Application | Select-Object -First 1).Source
$dllName = 'gstplay-1.0-0.dll'
$sdkVersionHeader = Join-Path $Sdk 'include/gstreamer-1.0/gst/gstversion.h'
$bad = Join-Path $Source 'subprojects/gst-plugins-bad'
$gstLibraries = Join-Path $bad 'gst-libs'
$playSource = Join-Path $gstLibraries 'gst/play'

$sdkVersion = Get-Content -LiteralPath $sdkVersionHeader -Raw
foreach ($component in @{ MAJOR = 1; MINOR = 26; MICRO = 11 }.GetEnumerator()) {
    if ($sdkVersion -notmatch "(?m)^\s*#\s*define\s+GST_VERSION_$($component.Key)\s+\(\s*$($component.Value)\s*\)\s*$") {
        throw 'The build requires the GStreamer 1.26.11 Windows x64 MSVC SDK.'
    }
}
if ((Get-Content -LiteralPath (Join-Path $bad 'meson.build') -Raw) -notmatch "version\s*:\s*'1\.26\.11'") {
    throw 'The build requires the GStreamer 1.26.11 source tree.'
}
if ((Get-Content -LiteralPath (Join-Path $playSource 'gstplay.c') -Raw) -cnotmatch
    'if \(self->api_bus\)\r?\n\s+gst_bus_set_flushing \(self->api_bus, TRUE\);') {
    throw 'Apply gstplay-dispose.patch to the pinned source before building.'
}

function Get-GstPlayExports([string] $Library) {
    $lines = & $dumpbin /nologo /headers /exports $Library
    if ($LASTEXITCODE -ne 0 -or -not ($lines -match '^\s+8664 machine \(x64\)\s*$')) {
        throw "Could not read the x64 export table: $Library"
    }
    $exports = @(
        foreach ($line in $lines) {
            if ($line -match '^\s*(\d+)\s+[A-Fa-f0-9]+\s+[A-Fa-f0-9]{8}\s+(\S+)') {
                "$($Matches[1]) $($Matches[2])"
            }
        }
    )
    if ($exports.Count -ne 149) {
        throw "Expected 149 GStreamer 1.26.11 Play exports in ${Library}, found $($exports.Count)."
    }
    return $exports
}

$expectedExports = Get-GstPlayExports (Join-Path $Sdk "bin/$dllName")
$workPath = Join-Path ([IO.Path]::GetDirectoryName($Output)) ".gstplay-$([guid]::NewGuid())"
$work = [IO.Directory]::CreateDirectory($workPath)
try {
    # The inputs and link dependencies mirror gst-libs/gst/play/meson.build in 1.26.11.
    $sources = @(
        'gstplay.c', 'gstplay-signal-adapter.c', 'gstplay-video-renderer.c',
        'gstplay-media-info.c', 'gstplay-visualization.c', 'gstplay-video-overlay-video-renderer.c'
    ) | ForEach-Object { Join-Path $playSource $_ }
    $builtDll = Join-Path $work.FullName $dllName
    $importLibrary = Join-Path $work.FullName 'gstplay-1.0.lib'
    $includePaths = @(
        $gstLibraries,
        (Join-Path $Sdk 'include/gstreamer-1.0'),
        (Join-Path $Sdk 'include/glib-2.0'),
        (Join-Path $Sdk 'lib/glib-2.0/include'),
        (Join-Path $Sdk 'include')
    ) | ForEach-Object { "/I$_" }
    $libraries = @(
        'gstreamer-1.0.lib', 'gstbase-1.0.lib', 'gstvideo-1.0.lib', 'gstaudio-1.0.lib',
        'gsttag-1.0.lib', 'gstpbutils-1.0.lib', 'gobject-2.0.lib', 'glib-2.0.lib'
    ) | ForEach-Object { Join-Path (Join-Path $Sdk 'lib') $_ }
    $arguments = @(
        '/nologo', '/LD', '/MD', '/O2', '/std:c11', '-fuse-ld=lld',
        '/DBUILDING_GST_PLAY', '/DGST_USE_UNSTABLE_API', '/DG_LOG_DOMAIN="GStreamer-Play"',
        "/clang:-ffile-prefix-map=$Source=gstreamer-1.26.11",
        "/Fo$($work.FullName)/"
    )
    & $clang @arguments @includePaths @sources /link "/out:$builtDll" "/implib:$importLibrary" /machine:x64 /Brepro @libraries
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to build $dllName (exit code $LASTEXITCODE)."
    }
    $actualExports = Get-GstPlayExports $builtDll
    if (Compare-Object $expectedExports $actualExports -CaseSensitive) {
        throw "The rebuilt $dllName must preserve all official SDK export names and ordinals."
    }
    $null = [IO.Directory]::CreateDirectory($Output)
    $outputDll = Join-Path $Output $dllName
    [IO.File]::Copy($builtDll, $outputDll)
    Get-FileHash -LiteralPath $outputDll -Algorithm SHA256
} finally {
    $resolvedWork = (Resolve-Path -LiteralPath $workPath).ProviderPath
    if ($resolvedWork -eq $work.FullName) {
        Remove-Item -LiteralPath $resolvedWork -Recurse -Force
    }
}
