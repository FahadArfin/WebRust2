#requires -Version 7.3
[CmdletBinding(DefaultParameterSetName = 'Standalone')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Standalone')] [string] $Destination,
    [Parameter(Mandatory, ParameterSetName = 'Astra')] [string] $AstraDirectory,
    [string] $Sdk,
    [string] $PackageDirectory
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Run this installer in x64 PowerShell 7 on Windows.'
}
if ($Sdk -and $PackageDirectory) {
    throw 'Choose either the staged SDK or a directory containing the upstream MSIs.'
}

# Check every released file before staging the SDK or copying the host.
$documents = [ordered] @{
    'LICENSE' = 'LICENSE'
    'gst/COPYING.LGPL-2.1' = 'COPYING.LGPL-2.1'
    'THIRD_PARTY.md' = 'THIRD_PARTY.md'
    'THIRD_PARTY_NOTICES.txt' = 'THIRD_PARTY_NOTICES.txt'
    'RUST-STANDARD-LIBRARY-COPYRIGHT.html' = 'RUST-STANDARD-LIBRARY-COPYRIGHT.html'
}
$required = @(
    'README.md', 'install.ps1', 'runtime.ps1', 'runtime.sha256', 'astra-runtime.sha256',
    'sdk/stage.ps1', 'sdk/verify.ps1', 'sdk/activate.ps1',
    'payload/webrust2-mse.exe', 'payload/gstmse-1.0-0.dll', 'payload/gstplay-1.0-0.dll',
    'sources/gstmse-source.zip', 'sources/gstplay-source.zip'
) + @($documents.Keys)
$angleLibraries = @('libEGL.dll', 'libGLESv2.dll')
$anglePayload = @($angleLibraries | ForEach-Object { "payload/$_" })
$manifest = @{}
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'SHA256SUMS')) {
    if ($line -cnotmatch '^([0-9a-f]{64})  ([a-zA-Z0-9_./-]+)$') {
        throw 'Invalid bundle SHA256SUMS.'
    }
    $hash = $Matches[1]
    $name = $Matches[2]
    if (($name -cnotin $required -and $name -cnotin $anglePayload) -or $manifest.ContainsKey($name)) {
        throw "Unexpected bundle checksum entry $name."
    }
    $manifest[$name] = $hash
}
$angleEntries = @($anglePayload | Where-Object { $manifest.ContainsKey($_) })
if ($angleEntries.Count -ne 0 -and $angleEntries.Count -ne $anglePayload.Count) {
    throw 'The package must list both ANGLE DLLs together.'
}
foreach ($name in $anglePayload) {
    if (!$manifest.ContainsKey($name) -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot $name))) {
        throw "Unexpected unlisted ANGLE payload $name."
    }
}
foreach ($name in ($required + $angleEntries)) {
    $item = Get-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Force
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash -ine $manifest[$name]) {
        throw "Bundle SHA-256 verification failed for $name."
    }
}

if ($PSCmdlet.ParameterSetName -eq 'Astra') {
    $astra = Get-Item -LiteralPath (Join-Path $AstraDirectory 'astra.exe') -Force
    if ($astra.PSIsContainer -or ($astra.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Select the directory containing the installed astra.exe.'
    }
    $Destination = Join-Path $astra.DirectoryName 'WebRust2/mse'
}

$target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$target = [IO.Path]::TrimEndingDirectorySeparator($target)
if ($target -notmatch '^[A-Za-z]:[\\/].+' -or $target.Contains(';')) {
    throw 'Choose a directory on a local drive with no semicolons in its path.'
}
$drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($target))
if ($drive.DriveType -notin @('Fixed', 'Removable', 'Ram', 'CDRom')) {
    throw 'The runtime must be installed on a local Windows drive.'
}

if (Test-Path -LiteralPath $target) { throw "Choose a fresh installation directory. Already exists: $target" }
$parent = [IO.Path]::GetDirectoryName($target)
for ($folder = $parent; $folder; $folder = [IO.Path]::GetDirectoryName($folder)) {
    if (Test-Path -LiteralPath $folder) {
        $item = Get-Item -LiteralPath $folder -Force
        if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "The installation path requires ordinary directories: $folder"
        }
    }
}
if ($Sdk) {
    $item = Get-Item -LiteralPath $Sdk
    if (!$item.PSIsContainer) { throw 'Select the directory containing the staged SDK.' }
    $Sdk = $item.FullName
}
if ($PackageDirectory) {
    $item = Get-Item -LiteralPath $PackageDirectory
    if (!$item.PSIsContainer) { throw 'Select the directory containing both pinned upstream MSIs.' }
    $PackageDirectory = $item.FullName
}

$null = [IO.Directory]::CreateDirectory($parent)
$scratchName = ".webrust2-install-$([guid]::NewGuid().ToString('N'))"
$scratch = Join-Path $parent $scratchName
$null = New-Item -ItemType Directory -Path $scratch
$app = Join-Path $scratch 'app'
try {
    if (!$Sdk) {
        $Sdk = Join-Path $scratch 'sdk'
        $arguments = @('-NoLogo', '-NoProfile', '-NonInteractive', '-File',
            (Join-Path $PSScriptRoot 'sdk/stage.ps1'), '-Destination', $Sdk)
        if ($PackageDirectory) { $arguments += @('-PackageDirectory', $PackageDirectory) }
        & (Join-Path $PSHOME 'pwsh.exe') @arguments
        if ($LASTEXITCODE -ne 0) { throw 'Could not stage the checksum-pinned GStreamer SDK.' }
    }

    & (Join-Path $PSScriptRoot 'runtime.ps1') -Sdk $Sdk -Destination $app `
        -MseLibrary (Join-Path $PSScriptRoot 'payload/gstmse-1.0-0.dll') `
        -PlayLibrary (Join-Path $PSScriptRoot 'payload/gstplay-1.0-0.dll') `
        -MseSha256 $manifest['payload/gstmse-1.0-0.dll'] -PlaySha256 $manifest['payload/gstplay-1.0-0.dll']

    $copies = [ordered] @{ 'payload/webrust2-mse.exe' = 'webrust2-mse.exe' }
    foreach ($name in $documents.Keys) { $copies[$name] = $documents[$name] }
    $installed = @{}
    foreach ($name in $copies.Keys) {
        $filename = $copies[$name]
        $file = Join-Path $app $filename
        [IO.File]::Copy((Join-Path $PSScriptRoot $name), $file)
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ine $manifest[$name]) {
            throw "Failed copy verification for $filename."
        }
        $installed[$filename] = $manifest[$name]
    }
    foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'astra-runtime.sha256')) {
        if ($line -cnotmatch '^([0-9a-f]{64})  (bin|lib/gstreamer-1\.0)/([a-zA-Z0-9_+.-]+\.dll)$') {
            throw 'Invalid Astra runtime inventory.'
        }
        $hash = $Matches[1]
        $filename = if ($Matches[2] -eq 'bin') { $Matches[3] } else { "gst/lib/gstreamer-1.0/$($Matches[3])" }
        $file = Join-Path $app $filename
        if ($filename -in $angleLibraries) {
            $name = "payload/$filename"
            if ($filename -cnotin $angleLibraries -or $manifest[$name] -cne $hash) {
                throw "The Astra runtime inventory disagrees with the ANGLE payload for $filename."
            }
            [IO.File]::Copy((Join-Path $PSScriptRoot $name), $file)
        }
        if ($installed.ContainsKey($filename) -or
            (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ine $hash) {
            throw "Staged runtime verification failed for $filename."
        }
        $installed[$filename] = $hash
    }
    foreach ($name in $angleEntries) {
        if (!$installed.ContainsKey([IO.Path]::GetFileName($name))) {
            throw "The Astra runtime inventory is missing $name."
        }
    }
    $names = [string[]] $installed.Keys
    [Array]::Sort($names, [StringComparer]::Ordinal)
    $hashes = foreach ($name in $names) { "$($installed[$name])  $name" }
    [IO.File]::WriteAllText((Join-Path $app 'SHA256SUMS'), ($hashes -join "`n") + "`n")

    [IO.Directory]::Move($app, $target)
} finally {
    $item = Get-Item -LiteralPath $scratch -Force -ErrorAction SilentlyContinue
    if ($item -and $item.Parent.FullName -ieq $parent -and $item.Name -ceq $scratchName -and
        !($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $item.FullName -Recurse -Force
    }
}
Write-Host "Installed the verified WebRust2 MSE host in $target"
