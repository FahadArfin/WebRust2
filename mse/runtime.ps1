# Stage a private local runtime from the checksum-verified Windows x64 SDK.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Sdk,
    [Parameter(Mandatory)][string]$MseLibrary,
    [Parameter(Mandatory)][string]$PlayLibrary,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$PlaySha256,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$MseSha256,
    [Parameter(Mandatory)][string]$Destination
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -and $PSVersionTable.PSVersion.Major -ge 6) { throw 'Windows x64 required.' }
$sdkRoot = (Get-Item -LiteralPath $Sdk).FullName
$target = [IO.Path]::GetFullPath($Destination)
$play = Get-Item -LiteralPath $PlayLibrary
if ($play.Name -ine 'gstplay-1.0-0.dll' -or $play.PSIsContainer) {
    throw 'Supply the rebuilt gstplay-1.0-0.dll from the WebRust2 GStreamer build.'
}
$playHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $play.FullName).Hash
if ($PlaySha256 -and $playHash -ine $PlaySha256) { throw 'Unexpected WebRust2 GstPlay library hash.' }
$replacement = Get-Item -LiteralPath $MseLibrary
if ($replacement.Name -ine 'gstmse-1.0-0.dll' -or $replacement.PSIsContainer) {
    throw 'Supply the rebuilt gstmse-1.0-0.dll from the WebRust2 GStreamer build.'
}
$replacementHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $replacement.FullName).Hash
if ($MseSha256 -and $replacementHash -ine $MseSha256) { throw 'Unexpected WebRust2 MSE library hash.' }

if (Test-Path -LiteralPath $target) {
    $existing = Get-Item -LiteralPath $target
    if (!$existing.PSIsContainer -or ($existing.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Use an ordinary target folder.'
    }
    foreach ($item in Get-ChildItem -LiteralPath $target -Force) {
        if ($item.PSIsContainer -or $item.Name -notin @('webrust2-mse.exe','README.md','THIRD_PARTY.md','LICENSE','SHA256SUMS')) {
            throw "Use a fresh runtime directory. Unexpected existing file or folder $($item.Name)."
        }
    }
}
$approved = foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'runtime.sha256')) {
    if ($line -cnotmatch '^([0-9a-f]{64})  (bin|lib/gstreamer-1\.0)/([a-zA-Z0-9_+.-]+\.dll)$') {
        throw 'Invalid SDK runtime inventory.'
    }
    $hash = $Matches[1]
    $subdir = $Matches[2]
    $file = $Matches[3]
    $source = Join-Path $sdkRoot "$subdir/$file"
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $source).Hash -ne $hash) {throw "Unexpected GStreamer dependency $file"}
    if ($subdir -eq 'bin' -and $file -eq 'gstmse-1.0-0.dll') {
        if ($replacementHash -ieq $hash) { throw 'The stock library lacks the required MediaSource fixes.' }
        $source = $replacement.FullName
        $hash = $replacementHash
    }
    if ($subdir -eq 'bin' -and $file -eq 'gstplay-1.0-0.dll') {
        if ($playHash -ieq $hash) { throw 'The stock library lacks the GstPlay disposal guard.' }
        $source = $play.FullName
        $hash = $playHash
    }
    $folder = if ($subdir -eq 'bin') { $target } else { Join-Path $target 'gst/lib/gstreamer-1.0' }
    [pscustomobject]@{Source=$source; Folder=$folder; Name=$file; Hash=$hash}
}
[void][IO.Directory]::CreateDirectory((Join-Path $target 'gst/lib/gstreamer-1.0'))
foreach ($entry in $approved) {
    $path = Join-Path $entry.Folder $entry.Name
    [IO.File]::Copy($entry.Source, $path, $false)
    if ((Get-FileHash -LiteralPath $path).Hash -ne $entry.Hash) {throw "Failed copy verification for $path"}
}
Write-Host "Verified and staged $($approved.Count) private runtime files in $target"
