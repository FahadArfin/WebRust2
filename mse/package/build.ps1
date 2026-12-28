#requires -Version 7.3
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Executable,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $ExecutableSha256,
    [Parameter(Mandatory)] [string] $MseLibrary,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $MseSha256,
    [Parameter(Mandatory)] [string] $PlayLibrary,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PlaySha256,
    [Parameter(Mandatory)] [string] $MseSource,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $MseSourceSha256,
    [Parameter(Mandatory)] [string] $PlaySource,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PlaySourceSha256,
    [Parameter(Mandatory)] [string] $NoticesDirectory,
    [Parameter(Mandatory)] [string] $Output,
    [ValidateNotNullOrEmpty()] [string] $GlesLibrary,
    [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $GlesSha256,
    [ValidateNotNullOrEmpty()] [string] $EglLibrary,
    [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $EglSha256
)

$ErrorActionPreference = 'Stop'
$angleParameters = @('GlesLibrary', 'GlesSha256', 'EglLibrary', 'EglSha256')
$angleParameterCount = @($angleParameters | Where-Object { $PSBoundParameters.ContainsKey($_) }).Count
if ($angleParameterCount -ne 0 -and $angleParameterCount -ne $angleParameters.Count) {
    throw 'Supply -GlesLibrary, -GlesSha256, -EglLibrary, and -EglSha256 together.'
}
$angleLibraries = @('libEGL.dll', 'libGLESv2.dll')
$workspace = Split-Path -Parent $PSScriptRoot
$archivePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if ([IO.Path]::GetExtension($archivePath) -ine '.zip') {
    throw 'Specify a fresh .zip path for -Output.'
}
$checksumPath = "$archivePath.sha256"
if ((Test-Path -LiteralPath $archivePath) -or (Test-Path -LiteralPath $checksumPath)) {
    throw 'The output ZIP and its checksum must have fresh paths.'
}

function Assert-X64Image {
    param([IO.Stream] $Stream, [bool] $Dll, [string] $Name)

    $reader = [IO.BinaryReader]::new($Stream, [Text.Encoding]::UTF8, $true)
    try {
        if ($Stream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5A4D) {
            throw "Expected a Windows x64 PE image for $Name."
        }
        $Stream.Position = 0x3C
        $offset = $reader.ReadUInt32()
        if ($offset -lt 64 -or $offset -gt $Stream.Length - 26) {
            throw "Invalid PE header for $Name."
        }
        $Stream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw "Expected a Windows x64 PE image for $Name."
        }
        $Stream.Position = $offset + 20
        $optionalSize = $reader.ReadUInt16()
        $flags = $reader.ReadUInt16()
        if ($optionalSize -lt 2 -or $optionalSize -gt ($Stream.Length - $offset - 24) -or
            ($flags -band 0x0002) -eq 0 -or [bool]($flags -band 0x2000) -ne $Dll -or
            $reader.ReadUInt16() -ne 0x020B) {
            throw "Unexpected Windows x64 image type for $Name."
        }
    } finally {
        $reader.Dispose()
    }
}

function Assert-SourceArchive {
    param([IO.Stream] $Stream, [string] $Module, [string] $SourceFile)

    $modulePath = "subprojects/gst-plugins-bad/gst-libs/gst/$Module"
    $metadata = @('README.md', 'build.ps1', 'subprojects/gst-plugins-bad/COPYING',
        'subprojects/gst-plugins-bad/meson.build', "$modulePath/meson.build")
    if ($Module -ceq 'play') { $metadata += 'gstplay-dispose.patch' }
    $sourceName = if ($Module -ceq 'mse') { '(gst[a-z0-9-]+|mse(-prelude)?)' } else { '(gstplay[a-z-]*|play(-prelude)?)' }
    $sourcePattern = "^$modulePath/$sourceName\.[ch]$"

    $zip = [IO.Compression.ZipArchive]::new($Stream, [IO.Compression.ZipArchiveMode]::Read, $true)
    try {
        $entries = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($entry in $zip.Entries) {
            $name = $entry.FullName
            if (($name -cnotin $metadata -and $name -cnotmatch $sourcePattern) -or !$entries.Add($name)) {
                throw "Unexpected entry in the $Module corresponding-source ZIP: $name"
            }
        }
        foreach ($name in ($metadata + "$modulePath/$SourceFile")) {
            if (!$entries.Contains($name)) {
                throw "The $Module corresponding-source ZIP is missing $name."
            }
        }
    } finally {
        $zip.Dispose()
    }
}

function Add-ZipEntry {
    param([IO.Compression.ZipArchive] $Zip, [string] $Name, [IO.Stream] $InputStream)

    $entry = $Zip.CreateEntry($Name, [IO.Compression.CompressionLevel]::NoCompression)
    $entry.LastWriteTime = [DateTimeOffset]::new(2000, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
    $entry.ExternalAttributes = 0
    $destination = $entry.Open()
    try {
        $InputStream.Position = 0
        $InputStream.CopyTo($destination)
    } finally {
        $destination.Dispose()
    }
}

$inputs = @{
    'payload/webrust2-mse.exe' = @{ Path = $Executable; Sha256 = $ExecutableSha256; Type = 'exe' }
    'payload/gstmse-1.0-0.dll' = @{ Path = $MseLibrary; Sha256 = $MseSha256; Type = 'dll' }
    'payload/gstplay-1.0-0.dll' = @{ Path = $PlayLibrary; Sha256 = $PlaySha256; Type = 'dll' }
    'sources/gstmse-source.zip' = @{ Path = $MseSource; Sha256 = $MseSourceSha256; Type = 'mse' }
    'sources/gstplay-source.zip' = @{ Path = $PlaySource; Sha256 = $PlaySourceSha256; Type = 'play' }
    'THIRD_PARTY_NOTICES.txt' = @{ Path = Join-Path $NoticesDirectory 'THIRD_PARTY_NOTICES.txt' }
    'RUST-STANDARD-LIBRARY-COPYRIGHT.html' = @{ Path = Join-Path $NoticesDirectory 'RUST-STANDARD-LIBRARY-COPYRIGHT.html' }
}
if ($angleParameterCount) {
    $inputs['payload/libEGL.dll'] = @{ Path = $EglLibrary; Sha256 = $EglSha256; Type = 'dll' }
    $inputs['payload/libGLESv2.dll'] = @{ Path = $GlesLibrary; Sha256 = $GlesSha256; Type = 'dll' }
}
$textFiles = @{
    'README.md' = Join-Path $PSScriptRoot 'INSTALL.md'
    'install.ps1' = Join-Path $PSScriptRoot 'install.ps1'
    'LICENSE' = Join-Path $workspace '../native/LICENSE'
    'THIRD_PARTY.md' = Join-Path $workspace 'THIRD_PARTY.md'
    'gst/COPYING.LGPL-2.1' = Join-Path $workspace 'gst/COPYING.LGPL-2.1'
    'runtime.ps1' = Join-Path $workspace 'runtime.ps1'
    'runtime.sha256' = Join-Path $workspace 'runtime.sha256'
    'sdk/stage.ps1' = Join-Path $workspace 'sdk/stage.ps1'
    'sdk/verify.ps1' = Join-Path $workspace 'sdk/verify.ps1'
    'sdk/activate.ps1' = Join-Path $workspace 'sdk/activate.ps1'
}

$utf8 = [Text.UTF8Encoding]::new($false, $true)
$text = @{}
foreach ($name in $textFiles.Keys) {
    $text[$name] = [IO.File]::ReadAllText($textFiles[$name], $utf8).Replace("`r`n", "`n")
}
$patchedInventory = $text['runtime.sha256']
foreach ($name in @('gstmse-1.0-0.dll', 'gstplay-1.0-0.dll')) {
    $approved = $inputs["payload/$name"].Sha256.ToLowerInvariant()
    $pattern = "(?m)^(?<hash>[0-9a-f]{64})  bin/$([regex]::Escape($name))$"
    $entries = [regex]::Matches($patchedInventory, $pattern)
    if ($entries.Count -ne 1 -or $entries[0].Groups['hash'].Value -ceq $approved) {
        throw "Supply a reviewed replacement for $name and retain the pinned stock inventory."
    }
    $patchedInventory = $patchedInventory -creplace $pattern, "$approved  bin/$name"
}
if ($angleParameterCount) {
    foreach ($name in $angleLibraries) {
        if ($patchedInventory -match "(?m)  bin/$([regex]::Escape($name))$") {
            throw "The stock runtime inventory already contains $name."
        }
        $approved = $inputs["payload/$name"].Sha256.ToLowerInvariant()
        $patchedInventory = $patchedInventory.TrimEnd("`n") + "`n$approved  bin/$name`n"
    }
}
$text['astra-runtime.sha256'] = $patchedInventory

# Keep the supplied notice bytes intact and verify the attribution file against them.
$notices = [IO.File]::ReadAllBytes((Get-Item -LiteralPath $inputs['THIRD_PARTY_NOTICES.txt'].Path).FullName)
$noticeHeader = ($utf8.GetString($notices).Replace("`r`n", "`n") -split '(?m)^The target-filtered Cargo graph', 2)[0]
$noticeDigest = [regex]::Match($noticeHeader, '(?m)^Rust attribution SHA-256: ([0-9a-f]{64})$')
if ($noticeHeader -cnotmatch '(?m)^Cargo notices$' -or
    $noticeHeader -cnotmatch '(?m)^Target: x86_64-pc-windows-msvc$' -or
    $noticeHeader -cnotmatch '(?m)^Corresponding modified source: https://\S+$' -or
    !$noticeDigest.Success) {
    throw 'Supply complete generated Windows x64 notices with a public HTTPS source URL.'
}
$inputs['THIRD_PARTY_NOTICES.txt'].Sha256 = [Convert]::ToHexString(
    [Security.Cryptography.SHA256]::HashData($notices)
)
$inputs['RUST-STANDARD-LIBRARY-COPYRIGHT.html'].Sha256 = $noticeDigest.Groups[1].Value

$names = [string[]] (@($inputs.Keys) + @($text.Keys))
[Array]::Sort($names, [StringComparer]::Ordinal)
$outputDirectory = [IO.Path]::GetDirectoryName($archivePath)
$null = [IO.Directory]::CreateDirectory($outputDirectory)
$temporaryZip = Join-Path $outputDirectory ".$([guid]::NewGuid().ToString('N')).zip"
$temporaryChecksum = "$temporaryZip.sha256"

try {
    $zip = [IO.Compression.ZipFile]::Open($temporaryZip, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $hashes = foreach ($name in $names) {
            if ($inputs.ContainsKey($name)) {
                $inputFile = $inputs[$name]
                $item = Get-Item -LiteralPath $inputFile.Path -Force
                if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                    throw "Expected a regular file for $name."
                }
                $stream = [IO.File]::OpenRead($item.FullName)
            } else {
                $stream = [IO.MemoryStream]::new($utf8.GetBytes($text[$name]), $false)
            }

            try {
                $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
                if ($inputs.ContainsKey($name)) {
                    if ($digest -ine $inputFile.Sha256) { throw "SHA-256 mismatch for $name." }
                    $stream.Position = 0
                    switch ($inputFile.Type) {
                        'exe' { Assert-X64Image -Stream $stream -Dll $false -Name $name }
                        'dll' { Assert-X64Image -Stream $stream -Dll $true -Name $name }
                        'mse' { Assert-SourceArchive -Stream $stream -Module mse -SourceFile gstsourcebuffer.c }
                        'play' { Assert-SourceArchive -Stream $stream -Module play -SourceFile gstplay.c }
                    }
                }
                Add-ZipEntry -Zip $zip -Name $name -InputStream $stream
                "$digest  $name"
            } finally {
                $stream.Dispose()
            }
        }
        $manifest = [IO.MemoryStream]::new($utf8.GetBytes(($hashes -join "`n") + "`n"), $false)
        try {
            Add-ZipEntry -Zip $zip -Name 'SHA256SUMS' -InputStream $manifest
        } finally {
            $manifest.Dispose()
        }
    } finally {
        $zip.Dispose()
    }

    $zipHash = (Get-FileHash -LiteralPath $temporaryZip -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText($temporaryChecksum, "$zipHash  $([IO.Path]::GetFileName($archivePath))`n", $utf8)
    [IO.File]::Move($temporaryZip, $archivePath)
    try {
        [IO.File]::Move($temporaryChecksum, $checksumPath)
    } catch {
        [IO.File]::Delete($archivePath)
        throw
    }
} finally {
    [IO.File]::Delete($temporaryZip)
    [IO.File]::Delete($temporaryChecksum)
}
Write-Host "Package: $archivePath"
Write-Host "Checksum: $checksumPath"
