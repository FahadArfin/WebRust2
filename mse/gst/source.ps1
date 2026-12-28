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
$msePath = "$badPath/gst-libs/gst/mse"
$mesonPath = Join-Path $Source "$badPath/meson.build"
if ((Get-Content -LiteralPath $mesonPath -Raw) -notmatch "version\s*:\s*'1\.26\.11'") {
    throw 'The source ZIP requires the patched GStreamer 1.26.11 tree.'
}
$sourceBuffer = Join-Path $Source "$msePath/gstsourcebuffer.c"
if (-not (Select-String -LiteralPath $sourceBuffer -Pattern 'gst_webrust2_mse_revision' -SimpleMatch -Quiet)) {
    throw 'Use the same patched GStreamer source prepared for the WebRust2 MSE DLL build.'
}

$files = [ordered] @{
    'build.ps1' = Join-Path $PSScriptRoot 'build.ps1'
    "$badPath/COPYING" = Join-Path $Source "$badPath/COPYING"
    "$badPath/meson.build" = $mesonPath
    "$msePath/meson.build" = Join-Path $Source "$msePath/meson.build"
}
foreach ($file in Get-ChildItem -LiteralPath (Join-Path $Source $msePath) -File) {
    if ($file.Name -cmatch '^(gst[a-z0-9-]+|mse(-prelude)?)\.[ch]$') {
        $files["$msePath/$($file.Name)"] = $file.FullName
    }
}
$names = [string[]] $files.Keys
[Array]::Sort($names, [StringComparer]::Ordinal)

$instructions = @'
# WebRust2 GStreamer MSE corresponding source

This archive contains the patched MSE source from GStreamer 1.26.11
(`gst-plugins-bad`) and the Windows x64 build script used for the replacement
library. See `subprojects/gst-plugins-bad/COPYING` for the LGPL 2.1 license text
and the individual source files for notices.

Use PowerShell 7.3 or later in an x64 Visual Studio Developer PowerShell.
Put Python 3, clang-cl.exe, and lld-link.exe on PATH. Obtain and stage the
GStreamer 1.26.11 Windows x64 MSVC runtime and development MSIs from
https://gstreamer.freedesktop.org/pkg/windows/1.26.11/msvc/
in the same SDK directory.

Run the following from this extracted directory with your absolute SDK
and output paths.

    .\build.ps1 -Sdk 'D:\wr-sdk' -Source (Get-Location).ProviderPath -Output 'D:\wr-gst-mse'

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
        $instructionBytes = [Text.Encoding]::UTF8.GetBytes($instructions.Replace("`r`n", "`n"))
        $stream = $readme.Open()
        try {
            $stream.Write($instructionBytes, 0, $instructionBytes.Length)
        } finally {
            $stream.Dispose()
        }
        foreach ($name in $names) {
            $entry = $archive.CreateEntry($name, [IO.Compression.CompressionLevel]::NoCompression)
            $entry.LastWriteTime = $timestamp
            $stream = $entry.Open()
            try {
                $fileBytes = [IO.File]::ReadAllBytes($files[$name])
                $stream.Write($fileBytes, 0, $fileBytes.Length)
            } finally {
                $stream.Dispose()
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
