# Extract both GStreamer MSIs as an administrative image. Do not install a product.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $Destination,
    [string] $PackageDirectory
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or -not [Environment]::Is64BitOperatingSystem) {
    throw 'Staging requires 64-bit Windows.'
}
if ($Destination -notmatch '^[a-zA-Z]:[\\/]' -or $Destination.Contains(';')) {
    throw 'Specify an absolute local directory without semicolons for -Destination.'
}

$version = '1.26.11'
$baseUrl = "https://gstreamer.freedesktop.org/data/pkg/windows/$version/msvc"
# Review both upstream .msi.sha256sum files when updating this pair.
$packages = [ordered] @{
    "gstreamer-1.0-msvc-x86_64-$version.msi" = '31cbc21fa0950b5c1e79c80959b2799805cb05a7a35953a13a9f790776137605'
    "gstreamer-1.0-devel-msvc-x86_64-$version.msi" = 'af0a0720692052aaf5fb0cf2847ef34a87016ef0f914328d516f049e6c86f587'
}
$root = [IO.Path]::GetFullPath($Destination)
$manifest = Join-Path $root '.astra-gstreamer.sha256'
$expected = @($packages.Keys | ForEach-Object { "$($packages[$_])  $_" })

if (Test-Path -LiteralPath $manifest -PathType Leaf) {
    if (((Get-Content -LiteralPath $manifest) -join "`n") -cne ($expected -join "`n")) {
        throw "SDK package pins changed. Choose an empty destination instead of overwriting $root."
    }
} else {
    if ((Test-Path -LiteralPath $root) -and (Get-ChildItem -LiteralPath $root -Force | Select-Object -First 1)) {
        throw "Refusing to overwrite a nonempty destination: $root"
    }
    [IO.Directory]::CreateDirectory($root) | Out-Null
    $work = Join-Path $root ('.gst-' + [IO.Path]::GetRandomFileName())
    [IO.Directory]::CreateDirectory($work) | Out-Null
    try {
        $image = Join-Path $work 'image'
        foreach ($name in $packages.Keys) {
            $msi = Join-Path $work $name
            if ($PackageDirectory) {
                Copy-Item -LiteralPath (Join-Path $PackageDirectory $name) -Destination $msi
            } else {
                Write-Host "Downloading $baseUrl/$name"
                & curl.exe --fail --location --silent --show-error --retry 3 --proto '=https' --output $msi "$baseUrl/$name"
                if ($LASTEXITCODE -ne 0) { throw "Download failed for $name (curl exit $LASTEXITCODE)." }
            }
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $msi).Hash -ine $packages[$name]) {
                throw "SHA-256 mismatch for $name"
            }
            Write-Host "Verified $name. Extracting administrative image."
            $arguments = "/a `"$msi`" /qn /norestart TARGETDIR=`"$image`""
            $process = Start-Process -FilePath "$env:WINDIR\System32\msiexec.exe" -ArgumentList $arguments `
                -WindowStyle Hidden -Wait -PassThru
            if ($process.ExitCode -ne 0) { throw "$name extraction failed (msiexec exit $($process.ExitCode))." }
        }

        $prefix = Join-Path $image 'PFiles64\gstreamer\1.0\msvc_x86_64'
        if (-not (Test-Path -LiteralPath (Join-Path $prefix 'lib\pkgconfig\gstreamer-mse-1.0.pc'))) {
            throw "Unexpected GStreamer MSI layout in $image."
        }
        foreach ($entry in Get-ChildItem -LiteralPath $prefix -Force) {
            Move-Item -LiteralPath $entry.FullName -Destination $root
        }
        Set-Content -LiteralPath $manifest -Value $expected -Encoding ascii
    } finally {
        # Remove only this invocation's private extraction tree.
        $scratch = Get-Item -LiteralPath $work -Force
        if ($scratch.Parent.FullName -eq (Get-Item -LiteralPath $root).FullName -and
            $scratch.Name.StartsWith('.gst-') -and -not ($scratch.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            Remove-Item -LiteralPath $scratch.FullName -Recurse -Force
        }
    }
}

& (Join-Path $PSScriptRoot 'verify.ps1') -Destination $root
& (Join-Path $PSScriptRoot 'activate.ps1') -Destination $root
if ((& $env:PKG_CONFIG --modversion gstreamer-mse-1.0) -ne $version -or $LASTEXITCODE -ne 0) {
    throw "Staged MSE library version does not match $version."
}
