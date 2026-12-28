[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $Destination
)

$ErrorActionPreference = 'Stop'

function Invoke-SdkCommand {
    param([string] $Executable, [string[]] $Arguments)

    # Capture native errors without triggering PowerShell's error handling.
    $ErrorActionPreference = 'Continue'
    $PSNativeCommandUseErrorActionPreference = $false
    $commandOutput = & $Executable @Arguments 2>&1
    [pscustomobject] @{
        ExitCode = $LASTEXITCODE
        Output = ($commandOutput -join "`n").Trim()
    }
}

function Get-SdkCommandOutput {
    param([string] $Executable, [string[]] $Arguments)

    $result = Invoke-SdkCommand $Executable $Arguments
    if ($result.ExitCode -ne 0) {
        throw "$(Split-Path -Leaf $Executable) $($Arguments -join ' ') exited with $($result.ExitCode). $($result.Output)"
    }
    return $result.Output
}

function Assert-X64Binary {
    param([string] $Path)

    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw "Invalid PE file: $Path" }
        $reader.BaseStream.Position = 0x3C
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw "Expected a Windows x64 binary: $Path"
        }
    } finally {
        $reader.Dispose()
    }
}

function Test-SdkFeature {
    param([string] $Feature, [switch] $Plugin)

    $arguments = if ($Plugin) { @('--plugin', $Feature) } else { @($Feature) }
    $result = Invoke-SdkCommand $gstInspect $arguments
    if ($result.ExitCode -ne 0) { return $false }

    $location = [regex]::Match($result.Output, '(?m)^\s*Filename[ \t]+(?<path>[^\r\n]+)')
    if (-not $location.Success) { throw "gst-inspect did not report a plugin file for $Feature." }
    $pluginFile = [IO.Path]::GetFullPath($location.Groups['path'].Value.Trim())
    if (-not $pluginFile.StartsWith($pluginDirectoryPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "GStreamer feature $Feature resolved outside the staged plugin directory: $pluginFile"
    }
    return $true
}

if ($Destination -notmatch '^(?:[A-Za-z]:[\\/]|[\\/]{2}[^\\/])') {
    throw 'Destination must be an absolute Windows path.'
}
$Destination = (Resolve-Path -LiteralPath $Destination).ProviderPath
$libraryDirectory = Join-Path $Destination 'lib'
$pkgConfigDirectory = Join-Path $libraryDirectory 'pkgconfig'
$pluginDirectory = Join-Path $libraryDirectory 'gstreamer-1.0'
$pluginDirectoryPrefix = $pluginDirectory + [IO.Path]::DirectorySeparatorChar
$gstInspect = Join-Path $Destination 'bin/gst-inspect-1.0.exe'

foreach ($file in @('include/gstreamer-1.0/gst/mse/mse.h', 'include/gstreamer-1.0/gst/play/play.h',
        'lib/gstmse-1.0.lib', 'lib/gstplay-1.0.lib')) {
    if (-not (Test-Path -LiteralPath (Join-Path $Destination $file) -PathType Leaf)) {
        throw "Missing SDK file: $file"
    }
}
Assert-X64Binary $gstInspect
Assert-X64Binary (Join-Path $Destination 'bin/gstmse-1.0-0.dll')
Assert-X64Binary (Join-Path $Destination 'bin/gstplay-1.0-0.dll')

$originalEnvironment = @{}
Get-ChildItem Env: | ForEach-Object { $originalEnvironment[$_.Name] = $_.Value }
$registry = Join-Path $Destination (".verify-registry-{0}.bin" -f [Guid]::NewGuid().ToString('N'))
try {
    & (Join-Path $PSScriptRoot 'activate.ps1') -Destination $Destination | Out-Null

    $pkgConfig = $env:PKG_CONFIG
    # Parse stable English labels even on localized build hosts.
    $env:LANGUAGE = 'C'
    $env:LC_ALL = 'C'
    $env:GST_PLUGIN_PATH = $null
    $env:GST_PLUGIN_PATH_1_0 = $null
    $env:GST_PLUGIN_SYSTEM_PATH_1_0 = $pluginDirectory
    $env:GST_PLUGIN_SCANNER = $null
    $env:GST_REGISTRY = $registry
    $env:GST_REGISTRY_1_0 = $registry
    $env:GST_REGISTRY_UPDATE = $null

    $runtime = Get-SdkCommandOutput $gstInspect @('--version')
    $runtimeVersion = [regex]::Match($runtime, '(?m)^GStreamer\s+(?<version>\d+\.\d+\.\d+)\b').Groups['version'].Value
    if (-not $runtimeVersion -or [version] $runtimeVersion -lt [version] '1.26.0') {
        throw "GStreamer 1.26.0 or newer is required. gst-inspect reported: $runtime"
    }
    Write-Host "GStreamer $runtimeVersion (Windows x64)"

    $packages = [ordered] @{
        'gstreamer-1.0' = 'gstreamer-1.0'
        'gstreamer-mse-1.0' = 'gstmse-1.0'
        'gstreamer-play-1.0' = 'gstplay-1.0'
    }
    foreach ($package in $packages.Keys) {
        $version = Get-SdkCommandOutput $pkgConfig @('--modversion', $package)
        $flags = Get-SdkCommandOutput $pkgConfig @('--libs', $package)
        $pcPath = Get-SdkCommandOutput $pkgConfig @('--variable=pcfiledir', $package)
        $libPath = Get-SdkCommandOutput $pkgConfig @('--variable=libdir', $package)
        if (-not $pcPath -or [IO.Path]::GetFullPath($pcPath).TrimEnd('\') -ine $pkgConfigDirectory -or
            -not $libPath -or [IO.Path]::GetFullPath($libPath).TrimEnd('\') -ine $libraryDirectory) {
            throw "$package did not resolve within the staged SDK (pcfiledir=$pcPath, libdir=$libPath)."
        }
        $expectedLibrary = [regex]::Escape($packages[$package])
        if ($version -ne $runtimeVersion -or $flags -notmatch "(?:^|\s)-l$expectedLibrary(?:\s|$)") {
            throw "$package reported unexpected version or linker flags ($version, $flags)."
        }
        Write-Host "$package $version $flags"
    }

    if (-not (Test-SdkFeature 'd3d11' -Plugin)) { throw 'The D3D11 plugin failed to load.' }
    Write-Host 'D3D11 plugin loaded'
    foreach ($decoder in @('d3d11h264dec', 'd3d11vp9dec')) {
        if (Test-SdkFeature $decoder) {
            Write-Host "$decoder available"
        } else {
            Write-Warning "$decoder was not registered on this host. Availability depends on the adapter and driver."
        }
    }

    $requiredFeatures = [ordered] @{
        'MSE' = @('msesrc')
        'Playback' = @('playbin3')
        'H.264' = @('avdec_h264', 'openh264dec', 'mfh264dec', 'd3d11h264dec')
        'VP9' = @('vp9dec', 'avdec_vp9', 'd3d11vp9dec')
        'AAC' = @('avdec_aac', 'mfaacdec', 'faad', 'fdkaacdec')
        'Opus' = @('opusdec')
        'WebM demuxing' = @('matroskademux')
    }
    foreach ($feature in $requiredFeatures.Keys) {
        $factories = $requiredFeatures[$feature]
        $available = $factories | Where-Object { Test-SdkFeature $_ } | Select-Object -First 1
        if (-not $available) { throw "$feature unavailable. Checked $($factories -join ', ')." }
        Write-Host "$feature ($available)"
    }

    Write-Host "Verified staged GStreamer SDK at $Destination"
} finally {
    Remove-Item -LiteralPath $registry -ErrorAction SilentlyContinue
    Get-ChildItem Env: | Where-Object { -not $originalEnvironment.ContainsKey($_.Name) } | ForEach-Object {
        [Environment]::SetEnvironmentVariable($_.Name, $null, 'Process')
    }
    foreach ($name in $originalEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $originalEnvironment[$name], 'Process')
    }
}
