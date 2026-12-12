$ErrorActionPreference = "Stop"

# Official v* GitHub release ships Windows static /MD libs. crates.io sherpa-onnx-sys
# still auto-downloads /MT (LNK2038 vs llama-cpp-2). Point SHERPA_ONNX_LIB_DIR at MD.

$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoLock = Join-Path $repoRoot "src-tauri/Cargo.lock"
$package = Select-String -Path $cargoLock -Pattern '^name = "sherpa-onnx-sys"$' -Context 0,1
if (@($package).Count -ne 1 -or $package.Context.PostContext[0] -notmatch '^version = "([0-9.]+)"$') {
    throw "Expected one locked sherpa-onnx-sys version in $cargoLock"
}
$ver = $Matches[1]

$slug = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq "Arm64") {
    "win-arm64"
} else {
    "win-x64"
}
$stem = "sherpa-onnx-v$ver-$slug-static-MD-Release-lib"
$destRoot = Join-Path $repoRoot "src-tauri/target/sherpa-onnx-prebuilt"
$archive = Join-Path $destRoot "$stem.tar.bz2"
# Digests from https://api.github.com/repos/k2-fsa/sherpa-onnx/releases/tags/v2.0.4
$sha256 = @{
    "2.0.4-win-x64" = "c9afb449c896c823fe29fb46d1a7e05fb064258547b3496ad227fad9f8ddaf07"
    "2.0.4-win-arm64" = "e677ff0d863eaaa0c80ca35944acf92dc3f4ee400a5757ab14dcd817afc461cb"
}["$ver-$slug"]
if (-not $sha256) {
    throw "Missing SHA256 for $stem"
}

if (-not (Test-Path $archive)) {
    New-Item -ItemType Directory -Force -Path $destRoot | Out-Null
    $url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v$ver/$stem.tar.bz2"
    Write-Host "Downloading $url"
    curl.exe -fL $url -o $archive
    if ($LASTEXITCODE -ne 0) {
        throw "curl failed: $url"
    }
}
if ((Get-FileHash -Path $archive -Algorithm SHA256).Hash -ne $sha256) {
    throw "SHA256 mismatch for $archive"
}
tar -xf $archive -C $destRoot
if ($LASTEXITCODE -ne 0) {
    throw "tar failed: $archive"
}

$libDir = Join-Path $destRoot "$stem/lib"
if (-not (Test-Path "$libDir/sherpa-onnx-c-api.lib")) {
    throw "Unpacked $stem but did not find sherpa-onnx-c-api.lib"
}

$libDir = (Resolve-Path $libDir).Path
Write-Host "SHERPA_ONNX_LIB_DIR=$libDir"
if ($env:GITHUB_ENV) {
    Add-Content -Path $env:GITHUB_ENV -Value "SHERPA_ONNX_LIB_DIR=$libDir"
}
