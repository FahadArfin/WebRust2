# Run in the PowerShell session that will build and run WebRust2.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Destination
)

if ($Destination -notmatch '^(?:[A-Za-z]:[\\/]|[\\/]{2}[^\\/])') {
    throw 'Destination must be an absolute Windows path to the staged GStreamer SDK.'
}

$sdk = Get-Item -LiteralPath $Destination -ErrorAction Stop
if (-not $sdk.PSIsContainer -or $sdk.FullName.Contains([IO.Path]::PathSeparator)) {
    throw 'Destination must be a directory whose path can be placed in PATH.'
}

$sdkBin = Join-Path $sdk.FullName 'bin'
$pkgConfig = Join-Path $sdkBin 'pkg-config.exe'
$libPkgConfig = Join-Path $sdk.FullName 'lib\pkgconfig'
$coreMetadata = Join-Path $libPkgConfig 'gstreamer-1.0.pc'
$pluginDir = Join-Path $sdk.FullName 'lib\gstreamer-1.0'
$pluginScanner = Join-Path $sdk.FullName 'libexec\gstreamer-1.0\gst-plugin-scanner.exe'
foreach ($requiredFile in @($pkgConfig, $coreMetadata, $pluginScanner)) {
    if (-not (Test-Path -LiteralPath $requiredFile -PathType Leaf)) {
        throw "Incomplete GStreamer SDK. Missing $requiredFile"
    }
}
if (-not (Test-Path -LiteralPath $pluginDir -PathType Container)) {
    throw "Incomplete GStreamer SDK. Missing $pluginDir"
}

$pkgConfigDirs = @($libPkgConfig)
$sharePkgConfig = Join-Path $sdk.FullName 'share\pkgconfig'
if (Test-Path -LiteralPath $sharePkgConfig -PathType Container) {
    $pkgConfigDirs += $sharePkgConfig
}

# The SDK's Windows pkg-config rebases prefixes from lib/pkgconfig or share/pkgconfig.
# A cross-compilation sysroot would change the native SDK's resolved include and library paths.
$env:GSTREAMER_1_0_ROOT_MSVC_X86_64 = $sdk.FullName
$env:PKG_CONFIG = $pkgConfig
$env:PKG_CONFIG_PATH = $pkgConfigDirs -join [IO.Path]::PathSeparator
$env:PKG_CONFIG_LIBDIR = $env:PKG_CONFIG_PATH

# Cargo's pkg-config crate checks target-specific overrides first.
${env:PKG_CONFIG_x86_64-pc-windows-msvc} = $env:PKG_CONFIG
${env:PKG_CONFIG_PATH_x86_64-pc-windows-msvc} = $env:PKG_CONFIG_PATH
${env:PKG_CONFIG_LIBDIR_x86_64-pc-windows-msvc} = $env:PKG_CONFIG_LIBDIR
$env:PKG_CONFIG_SYSROOT_DIR = $null
${env:PKG_CONFIG_SYSROOT_DIR_x86_64-pc-windows-msvc} = $null
$env:PKG_CONFIG_SYSROOT_DIR_x86_64_pc_windows_msvc = $null
$env:HOST_PKG_CONFIG_SYSROOT_DIR = $null
$env:TARGET_PKG_CONFIG_SYSROOT_DIR = $null

$env:GST_PLUGIN_PATH_1_0 = $pluginDir
$env:GST_PLUGIN_SYSTEM_PATH_1_0 = $pluginDir
$env:GST_PLUGIN_SCANNER_1_0 = $pluginScanner
$env:GST_REGISTRY_1_0 = Join-Path $sdk.FullName '.registry.bin'

$pathEntries = @($env:Path -split [IO.Path]::PathSeparator | Where-Object { $_ -and $_ -ne $sdkBin })
$env:Path = (@($sdkBin) + $pathEntries) -join [IO.Path]::PathSeparator
