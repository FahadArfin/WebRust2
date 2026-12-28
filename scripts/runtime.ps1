#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateNotNullOrEmpty()]
    [string] $Destination,

    [ValidateNotNullOrEmpty()]
    [string] $Archive
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$version = '0.9.0'
$archiveName = 'servo-x86_64-windows-msvc.zip'
$downloadUri = "https://github.com/servo/servo/releases/download/v$version/$archiveName"
$expectedSha256 = '138a9150ede0c7a0fd14c0fb2ba51742c02939d1a14600763a4fe58046722c57'

function Assert-EmptyDestination([string] $Path) {
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Ignore
    if ($null -eq $item) {
        return
    }
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "The Servo destination must be a new or empty directory. Choose another path: $Path"
    }
    if (Get-ChildItem -LiteralPath $Path -Force | Select-Object -First 1) {
        throw "The Servo destination already contains files. Choose a new or empty directory: $Path"
    }
}

$destinationPath = [IO.Path]::TrimEndingDirectorySeparator(
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
)
$destinationParent = [IO.Path]::GetDirectoryName($destinationPath)
if (-not $destinationParent) {
    throw 'Choose a Servo destination below the drive root.'
}
Assert-EmptyDestination $destinationPath

# Stage beside the destination so a new installation can be moved into place in one operation.
$scratchName = '.servo-runtime-' + [Guid]::NewGuid().ToString('N')
$scratchPath = [IO.Path]::GetFullPath([IO.Path]::Combine($destinationParent, $scratchName))
$destinationParent = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($destinationParent))
if ([IO.Path]::GetDirectoryName($scratchPath) -ne $destinationParent -or (Test-Path -LiteralPath $scratchPath)) {
    throw "Unable to reserve a staging directory beside $destinationPath"
}
$null = [IO.Directory]::CreateDirectory($scratchPath)

try {
    if ($PSBoundParameters.ContainsKey('Archive')) {
        $archivePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Archive)
    } else {
        $archivePath = Join-Path $scratchPath $archiveName
        Invoke-WebRequest -Uri $downloadUri -OutFile $archivePath
    }

    # Keep the verified archive open for extraction. Windows denies concurrent writes to this handle.
    $archiveStream = [IO.File]::Open($archivePath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $sha256 = [Security.Cryptography.SHA256]::Create()
        try {
            $actualSha256 = [BitConverter]::ToString($sha256.ComputeHash($archiveStream)).Replace('-', '')
        } finally {
            $sha256.Dispose()
        }
        if ($actualSha256 -ine $expectedSha256) {
            throw "Servo $version SHA-256 mismatch. Expected $expectedSha256, received $actualSha256."
        }
        $archiveStream.Position = 0

        $zip = [IO.Compression.ZipArchive]::new($archiveStream, [IO.Compression.ZipArchiveMode]::Read, $true)
        try {
            $entryPaths = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            foreach ($entry in $zip.Entries) {
                $entryPath = $entry.FullName
                if (-not $entryPath.StartsWith('servo/', [StringComparison]::Ordinal) -or
                    $entryPath -match '[\\:"<>|?*\x00-\x1f]|//|[ .](/|$)' -or
                    -not $entryPaths.Add($entryPath.TrimEnd('/'))) {
                    throw "Unexpected path in the Servo ZIP: $entryPath"
                }
            }
            $executableEntry = $zip.GetEntry('servo/servoshell.exe')
            $licenseEntry = $zip.GetEntry('servo/resources/resource_protocol/license.html.gz')
            if ($null -eq $executableEntry -or $executableEntry.Length -eq 0 -or $null -eq $licenseEntry) {
                throw 'The Servo ZIP must contain servoshell.exe and the packaged resources.'
            }

            [IO.Compression.ZipFileExtensions]::ExtractToDirectory($zip, $scratchPath)
        } finally {
            $zip.Dispose()
        }
    } finally {
        $archiveStream.Dispose()
    }

    $stagedRuntime = Join-Path $scratchPath 'servo'
    Assert-EmptyDestination $destinationPath
    if (-not [IO.Directory]::Exists($destinationPath)) {
        [IO.Directory]::Move($stagedRuntime, $destinationPath)
    } else {
        # Preserve an existing empty folder. Move the executable last so it signals a complete stage.
        $stagedItems = Get-ChildItem -LiteralPath $stagedRuntime -Force |
            Sort-Object -Property @{ Expression = { $_.Name -ieq 'servoshell.exe' } }, Name
        foreach ($item in $stagedItems) {
            $installedPath = Join-Path $destinationPath $item.Name
            if ($item.PSIsContainer) {
                [IO.Directory]::Move($item.FullName, $installedPath)
            } else {
                [IO.File]::Move($item.FullName, $installedPath)
            }
        }
    }
} finally {
    [IO.Directory]::Delete($scratchPath, $true)
}

Write-Output "Verified Servo $version staged at $destinationPath"
