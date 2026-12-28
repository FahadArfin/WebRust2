#requires -Version 7.3
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Source,
    [Parameter(Mandatory)] [string] $Output
)

$ErrorActionPreference = 'Stop'
if (-not [IO.Path]::IsPathFullyQualified($Source) -or -not [IO.Path]::IsPathFullyQualified($Output)) {
    throw 'Source and output ZIP paths must be absolute.'
}
$Source = (Resolve-Path -LiteralPath $Source).ProviderPath
$Output = [IO.Path]::GetFullPath($Output)
if ([IO.Path]::GetExtension($Output) -ine '.zip' -or (Test-Path -LiteralPath $Output)) {
    throw "Provide a fresh output ZIP path: $Output"
}

$badPath = 'subprojects/gst-plugins-bad'
$playPath = "$badPath/gst-libs/gst/play"
$mesonPath = Join-Path $Source "$badPath/meson.build"
if ((Get-Content -LiteralPath $mesonPath -Raw) -notmatch "version\s*:\s*'1\.26\.11'" -or
    (Get-Content -LiteralPath (Join-Path $Source "$playPath/gstplay.c") -Raw) -cnotmatch
        'if \(self->api_bus\)\r?\n\s+gst_bus_set_flushing \(self->api_bus, TRUE\);') {
    throw 'Use the patched GStreamer 1.26.11 source that was used to build the GstPlay DLL.'
}

$files = [ordered] @{
    'build.ps1' = Join-Path $PSScriptRoot 'build.ps1'
    'gstplay-dispose.patch' = Join-Path $PSScriptRoot 'gstplay-dispose.patch'
    "$badPath/COPYING" = Join-Path $Source "$badPath/COPYING"
    "$badPath/meson.build" = $mesonPath
    "$playPath/meson.build" = Join-Path $Source "$playPath/meson.build"
}
foreach ($file in Get-ChildItem -LiteralPath (Join-Path $Source $playPath) -File) {
    if ($file.Name -cmatch '^(gstplay[a-z-]*|play(-prelude)?)\.[ch]$') {
        $files["$playPath/$($file.Name)"] = $file.FullName
    }
}
$names = [string[]] $files.Keys
[Array]::Sort($names, [StringComparer]::Ordinal)

$instructions = @'
# WebRust2 GStreamer Play corresponding source

This archive contains the GStreamer 1.26.11 GstPlay source at revision
`e6ee9e63e033b9c8e343ba0bdfa7590ef81449ee` with the patch in
`gstplay-dispose.patch` applied. This patch backports the dispose null guard
from GStreamer commit `b8b17c948de515f72e91552e1f8607d370e8ba84`.
See `subprojects/gst-plugins-bad/COPYING` for the LGPL license text and the
individual source files for notices.

Use PowerShell 7.3 or later in an x64 Visual Studio Developer PowerShell
with `clang-cl.exe` and `lld-link.exe` on PATH. Obtain and stage the
GStreamer 1.26.11 Windows x64 MSVC runtime and development MSIs from
https://gstreamer.freedesktop.org/pkg/windows/1.26.11/msvc/
in the same SDK directory.

Run the following from the extracted directory with your absolute SDK
and output paths.

    .\build.ps1 -Sdk 'D:\wr-sdk' -Source (Get-Location).ProviderPath -Output 'D:\wr-gst-play'

'@

$parent = [IO.Path]::GetDirectoryName($Output)
$null = [IO.Directory]::CreateDirectory($parent)
$temporary = Join-Path $parent ".$([guid]::NewGuid()).zip"
$timestamp = [DateTimeOffset]::new(2000, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
try {
    $archive = [IO.Compression.ZipFile]::Open($temporary, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $readme = $archive.CreateEntry('README.md', [IO.Compression.CompressionLevel]::NoCompression)
        $readme.LastWriteTime = $timestamp
        $writer = [IO.StreamWriter]::new($readme.Open(), [Text.UTF8Encoding]::new($false))
        try {
            $writer.Write($instructions.Replace("`r`n", "`n"))
        } finally {
            $writer.Dispose()
        }
        foreach ($name in $names) {
            $entry = $archive.CreateEntry($name, [IO.Compression.CompressionLevel]::NoCompression)
            $entry.LastWriteTime = $timestamp
            $sourceStream = [IO.File]::OpenRead($files[$name])
            try {
                $entryStream = $entry.Open()
                try {
                    $sourceStream.CopyTo($entryStream)
                } finally {
                    $entryStream.Dispose()
                }
            } finally {
                $sourceStream.Dispose()
            }
        }
    } finally {
        $archive.Dispose()
    }
    [IO.File]::Move($temporary, $Output)
    Get-FileHash -LiteralPath $Output -Algorithm SHA256
} finally {
    if (Test-Path -LiteralPath $temporary) {
        Remove-Item -LiteralPath $temporary
    }
}
