param(
    [Parameter(Mandatory)] [string] $Sdk,
    [Parameter(Mandatory)] [string] $MseDll,
    [Parameter(Mandatory)] [string] $Output,
    [switch] $ExpectLeaks
)

$ErrorActionPreference = 'Stop'
$Sdk = (Resolve-Path -LiteralPath $Sdk).Path
$MseDll = (Resolve-Path -LiteralPath $MseDll).Path
if (Test-Path -LiteralPath $Output) { throw "Output already exists: $Output" }
$Output = [IO.Directory]::CreateDirectory($Output).FullName
$probeExe = Join-Path $Output 'mse-sample-ownership.exe'
$probeObject = Join-Path $Output 'mse-sample-ownership.obj'
$fixture = Join-Path $Output 'fixture.mp4'
$trace = Join-Path $Output 'gst-samples.log'

Copy-Item -LiteralPath $MseDll -Destination (Join-Path $Output 'gstmse-1.0-0.dll')
$includeFlags = @('include/gstreamer-1.0', 'include/glib-2.0', 'lib/glib-2.0/include') |
    ForEach-Object { '/I' + (Join-Path $Sdk $_) }
$libraries = @('gstmse-1.0.lib', 'gstreamer-1.0.lib', 'gobject-2.0.lib', 'glib-2.0.lib') |
    ForEach-Object { Join-Path (Join-Path $Sdk 'lib') $_ }
& clang-cl.exe /nologo /MD /std:c11 /DGST_USE_UNSTABLE_API -fuse-ld=lld `
    @includeFlags "/Fo$probeObject" "/Fe$probeExe" `
    (Join-Path $PSScriptRoot 'mse-sample-ownership.c') /link @libraries
if ($LASTEXITCODE -ne 0) { throw "Native harness compilation failed ($LASTEXITCODE)" }

& ffmpeg -hide_banner -nostdin -loglevel error -f lavfi `
    -i 'testsrc2=size=160x90:rate=12:duration=3.5' -an `
    -c:v libx264 -preset ultrafast -profile:v baseline -pix_fmt yuv420p `
    -g 12 -keyint_min 12 -sc_threshold 0 -bf 0 `
    -movflags empty_moov+default_base_moof+frag_keyframe $fixture
if ($LASTEXITCODE -ne 0) { throw "Fixture generation failed ($LASTEXITCODE)" }

$settings = @{
    Path = (Join-Path $Sdk 'bin') + [IO.Path]::PathSeparator + $env:Path
    GST_PLUGIN_PATH = ''
    GST_PLUGIN_PATH_1_0 = ''
    GST_PLUGIN_SYSTEM_PATH_1_0 = Join-Path $Sdk 'lib/gstreamer-1.0'
    GST_PLUGIN_SCANNER_1_0 = Join-Path $Sdk 'libexec/gstreamer-1.0/gst-plugin-scanner.exe'
    GST_REGISTRY = Join-Path $Output 'registry.bin'
    GST_DEBUG = 'GST_TRACER:7'
    GST_DEBUG_NO_COLOR = '1'
    GST_DEBUG_FILE = $trace
    GST_TRACERS = 'leaks(filters=GstSample)'
}
$previous = @{}
try {
    foreach ($name in $settings.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name)
        [Environment]::SetEnvironmentVariable($name, $settings[$name])
    }
    & $probeExe $fixture
    if ($LASTEXITCODE -ne 0) { throw "MSE probe failed ($LASTEXITCODE)" }
} finally {
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name])
    }
}

if (!(Select-String -LiteralPath $trace -Quiet -Pattern 'object-alive\.class, type-name=')) {
    throw 'Missing GstSample object-alive trace format'
}
$remaining = @(Select-String -LiteralPath $trace `
    -Pattern 'object-alive, type-name=\(string\)"?GstSample\b').Count
if ($ExpectLeaks -and $remaining -lt 24) {
    throw "The baseline failed to reproduce the leaked playback samples ($remaining found)"
}
if (!$ExpectLeaks -and $remaining -ne 0) {
    throw "The MSE pipeline retained $remaining GstSample objects after teardown"
}
[pscustomobject] @{ MseDllSha256 = (Get-FileHash -LiteralPath $MseDll).Hash; RemainingSamples = $remaining }
