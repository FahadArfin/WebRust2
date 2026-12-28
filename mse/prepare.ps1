# Materialize the reviewed Servo changes outside the WebRust2 Git history.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$revision = 'd3c09dcb1e33f1106af961a2bb2e9db953b1edf8'
$tree = Join-Path $PSScriptRoot 'upstream'
$patch = Join-Path $PSScriptRoot 'servo-mse.patch'
if (!(Test-Path -LiteralPath $patch -PathType Leaf)) {throw 'Missing Servo patch.'}
if (!(Test-Path -LiteralPath $tree)) {
    git -c core.longpaths=true -c core.autocrlf=false clone --no-tags --depth 1 --single-branch --branch v0.9.0 --filter=blob:none --sparse https://github.com/servo/servo.git $tree
    if ($LASTEXITCODE) {throw 'Could not retrieve Servo.'}
    git -C $tree config core.longpaths true
    git -C $tree config core.autocrlf false
    git -C $tree sparse-checkout set components ports/servoshell ports/support ffi/capi tests/capi tests/unit resources support
    if ($LASTEXITCODE) {throw 'Could not check out the pinned Servo source.'}
}
if ((git -C $tree rev-parse HEAD) -ne $revision) {throw 'Unexpected Servo revision. Use a fresh checkout.'}
if ((git -C $tree status --porcelain --untracked-files=all)) {
    throw 'Servo checkout has local edits. Keep them intact and prepare a new tree, or reuse an already patched checkout directly with Cargo.'
}
git -C $tree apply --check --index $patch
if ($LASTEXITCODE) {throw 'Patch does not match pinned Servo release.'}
git -C $tree apply --index $patch
if ($LASTEXITCODE) {throw 'Could not apply the WebRust2 MSE changes.'}
Write-Host "Prepared Servo $revision with WebRust2 MediaSource"
