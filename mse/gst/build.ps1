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
$python = (Get-Command python.exe -CommandType Application | Select-Object -First 1).Source
$mkenums = Join-Path $Sdk 'bin/glib-mkenums'
$dllName = 'gstmse-1.0-0.dll'
$originalDll = Join-Path $Sdk "bin/$dllName"
$sdkVersionHeader = Join-Path $Sdk 'include/gstreamer-1.0/gst/gstversion.h'
$bad = Join-Path $Source 'subprojects/gst-plugins-bad'
$gstLibraries = Join-Path $bad 'gst-libs'
$mseSource = Join-Path $gstLibraries 'gst/mse'

$sdkVersion = Get-Content -LiteralPath $sdkVersionHeader -Raw
foreach ($component in @{ MAJOR = 1; MINOR = 26; MICRO = 11 }.GetEnumerator()) {
    if ($sdkVersion -notmatch "(?m)^\s*#\s*define\s+GST_VERSION_$($component.Key)\s+\(\s*$($component.Value)\s*\)\s*$") {
        throw 'The build requires the GStreamer 1.26.11 Windows x64 MSVC SDK.'
    }
}
if ((Get-Content -LiteralPath (Join-Path $bad 'meson.build') -Raw) -notmatch "version\s*:\s*'1\.26\.11'") {
    throw 'The build requires the GStreamer 1.26.11 source tree.'
}

function Get-Exports([string] $Library, [int] $Count) {
    $lines = & $dumpbin /nologo /headers /exports $Library
    if ($LASTEXITCODE -ne 0) {
        throw "Could not read the export table: $Library"
    }
    if (-not ($lines -match '^\s+8664 machine \(x64\)\s*$')) {
        throw "Expected an x64 DLL: $Library"
    }
    $exports = @(
        foreach ($line in $lines) {
            if ($line -match '^\s*(\d+)\s+[A-Fa-f0-9]+\s+[A-Fa-f0-9]{8}\s+(\S+)') {
                "$($Matches[1]) $($Matches[2])"
            }
        }
    )
    if ($exports.Count -ne $Count) {
        throw "Expected $Count GStreamer 1.26.11 MSE exports in ${Library}, found $($exports.Count)."
    }
    return $exports
}

function New-EnumSources([string] $Name, [string] $Decorator, [string[]] $Headers) {
    $inputHeaders = $Headers | ForEach-Object { Join-Path $mseSource $_ }
    $headerStart = '#pragma once\n\n#include <glib-object.h>\n#include <gst/mse/mse-prelude.h>\n\nG_BEGIN_DECLS\n'
    $headerDeclaration = '{0}\nGType @enum_name@_get_type (void);\n#define @ENUMPREFIX@_TYPE_@ENUMSHORT@ (@enum_name@_get_type())\n' -f $Decorator
    $headerArguments = @(
        '--fhead', $headerStart
        '--fprod', '\n/* enumerations from "@basename@" */\n'
        '--eprod', "\n$headerDeclaration"
        '--ftail', '\nG_END_DECLS\n'
        '--output', (Join-Path $generatedMse "$Name.h")
    )
    & $python $mkenums @headerArguments @inputHeaders
    if ($LASTEXITCODE -ne 0) {
        throw "Could not generate $Name.h with glib-mkenums."
    }

    $bodyStart = '#include <gst/mse/{0}.h>\n' -f $Name
    $valueStart = @'
GType
@enum_name@_get_type (void)
{
  static gsize type_id;
  if (g_once_init_enter (&type_id)) {
    static const G@Type@Value values[] = {
'@
    $valueEnd = @'
      { 0, NULL, NULL }
    };
    GType registered = g_@type@_register_static ("@EnumName@", values);
    g_once_init_leave (&type_id, registered);
  }
  return (GType) type_id;
}
'@
    $bodyArguments = @(
        '--fhead', $bodyStart
        '--fprod', '\n#include <gst/mse/@basename@>\n'
        '--vhead', "\n$valueStart\n"
        '--vprod', '      { @VALUENAME@, "@VALUENAME@", "@valuenick@" },\n'
        '--vtail', "$valueEnd\n"
        '--output', (Join-Path $generatedMse "$Name.c")
    )
    & $python $mkenums @bodyArguments @inputHeaders
    if ($LASTEXITCODE -ne 0) {
        throw "Could not generate $Name.c with glib-mkenums."
    }
}

if (-not (Test-Path -LiteralPath $mkenums -PathType Leaf)) {
    throw "The staged development SDK is missing $mkenums."
}
$expectedExports = (Get-Exports $originalDll 51) + @(
    '52 gst_webrust2_mse_revision'
    '53 gst_webrust2_source_buffer_get_offset'
    '54 gst_webrust2_source_buffer_set_offset'
)
$work = [IO.Directory]::CreateTempSubdirectory('webrust2-gstmse-')
try {
    $generatedMse = Join-Path $work.FullName 'gst/mse'
    $null = New-Item -ItemType Directory -Path $generatedMse
    # These lists mirror gst-libs/gst/mse/meson.build in GStreamer 1.26.11.
    New-EnumSources 'mse-enumtypes' 'GST_MSE_API' @(
        'gstmediasource.h', 'gstsourcebuffer.h', 'gstsourcebufferlist.h',
        'gstmsesrc.h', 'mse.h', 'mse-prelude.h'
    )
    New-EnumSources 'mse-enumtypes-private' 'GST_MSE_PRIVATE' @(
        'gstappendpipeline-private.h', 'gstmediasourcesamplemap-private.h',
        'gstmediasourcetrackbuffer-private.h', 'gstmediasourcetrack-private.h',
        'gstmseeventqueue-private.h', 'gstmselogging-private.h', 'gstmsemediatype-private.h'
    )
    $sources = @(
        'gstappendpipeline.c', 'gstmediasourcesamplemap.c', 'gstmediasourcetrackbuffer.c',
        'gstmediasourcetrack.c', 'gstmseeventqueue.c', 'gstmselogging.c', 'gstmsemediatype.c',
        'gstmediasource.c', 'gstmsesrc.c', 'gstsourcebuffer.c', 'gstsourcebufferlist.c'
    ) | ForEach-Object { Join-Path $mseSource $_ }
    $sources += @(
        (Join-Path $generatedMse 'mse-enumtypes.c'),
        (Join-Path $generatedMse 'mse-enumtypes-private.c')
    )
    $builtDll = Join-Path $work.FullName $dllName
    $importLibrary = Join-Path $work.FullName 'gstmse-1.0.lib'
    $includePaths = @(
        $work.FullName, $gstLibraries,
        (Join-Path $Sdk 'include/gstreamer-1.0'),
        (Join-Path $Sdk 'include/glib-2.0'),
        (Join-Path $Sdk 'lib/glib-2.0/include'),
        (Join-Path $Sdk 'include')
    ) | ForEach-Object { "/I$_" }
    $libraries = @(
        'opus.lib', 'gstapp-1.0.lib', 'gstbase-1.0.lib', 'gstreamer-1.0.lib', 'gobject-2.0.lib', 'glib-2.0.lib'
    ) | ForEach-Object { Join-Path (Join-Path $Sdk 'lib') $_ }
    $arguments = @(
        '/nologo', '/LD', '/MD', '/O2', '/std:c11', '-fuse-ld=lld',
        '/DBUILDING_GST_MSE', '/DGST_USE_UNSTABLE_API', '/DG_LOG_DOMAIN="GStreamer-MSE"',
        "/clang:-ffile-prefix-map=$Source=gstreamer-1.26.11",
        "/Fo$($work.FullName)/"
    )
    & $clang @arguments @includePaths @sources /link "/out:$builtDll" "/implib:$importLibrary" /machine:x64 /Brepro @libraries
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to build $dllName (exit code $LASTEXITCODE)."
    }
    $actualExports = Get-Exports $builtDll 54
    if (Compare-Object $expectedExports $actualExports -CaseSensitive) {
        throw "The rebuilt $dllName must preserve the official SDK exports and add the WebRust2 revision and signed offset exports."
    }
    $null = [IO.Directory]::CreateDirectory($Output)
    $outputDll = Join-Path $Output $dllName
    [IO.File]::Copy($builtDll, $outputDll)
    Get-FileHash -LiteralPath $outputDll -Algorithm SHA256
} finally {
    # CreateTempSubdirectory owns this fresh directory and returns its absolute path.
    $resolvedWork = (Resolve-Path -LiteralPath $work.FullName).ProviderPath
    if ($resolvedWork -eq $work.FullName) {
        Remove-Item -LiteralPath $resolvedWork -Recurse -Force
    }
}
