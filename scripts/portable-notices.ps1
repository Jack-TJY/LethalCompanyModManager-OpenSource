param(
    [Parameter(Mandatory)][string]$LicenseDirectory,
    [Parameter(Mandatory)][string]$ScratchDirectory,
    [Parameter(Mandatory)][string]$Target
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$reportPath = Join-Path $ScratchDirectory 'cargo-about.json'
cargo about generate --manifest-path src-tauri/Cargo.toml --target $Target `
    --features tauri/custom-protocol --config (Join-Path $PSScriptRoot 'portable-about.toml') `
    --locked --fail --format json --output-file $reportPath
$report = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json

$rustNotices = foreach ($license in $report.licenses) {
    "$($license.name) ($($license.id))"
    $license.used_by.crate | Sort-Object name, version -Unique | ForEach-Object {
        "  $($_.name) $($_.version) — $($_.repository ?? $_.source)"
    }
    ''
    $license.text
    ''
}
$rustNotices | Set-Content -LiteralPath (Join-Path $LicenseDirectory 'Rust-dependencies.txt') -Encoding utf8

$bindings = $report.crates.package | Where-Object name -eq 'webview2-com-sys' | Select-Object -First 1
$bindingsDirectory = Split-Path -Parent $bindings.manifest_path
$bindingsCommit = (Get-Content -LiteralPath (Join-Path $bindingsDirectory '.cargo_vcs_info.json') -Raw |
    ConvertFrom-Json).git.sha1
$bindingLicense = "https://raw.githubusercontent.com/wravery/webview2-rs/$bindingsCommit/LICENSE"
Invoke-WebRequest -Uri $bindingLicense -OutFile (Join-Path $LicenseDirectory 'webview2-rs-MIT.txt') -TimeoutSec 30

$mplDirectory = Join-Path $LicenseDirectory 'MPL-source'
New-Item -ItemType Directory -Path $mplDirectory | Out-Null
$mplCrates = $report.licenses | Where-Object id -eq 'MPL-2.0' | ForEach-Object { $_.used_by.crate }
foreach ($crate in ($mplCrates | Sort-Object name, version -Unique)) {
    $crateDir = Split-Path -Parent $crate.manifest_path
    $registry = Split-Path -Leaf (Split-Path -Parent $crateDir)
    $registryRoot = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $crateDir))
    $archive = Join-Path $registryRoot "cache/$registry/$($crate.name)-$($crate.version).crate"
    Copy-Item -LiteralPath $archive -Destination $mplDirectory
}

$jsDependencies = @{
    'vue' = 'LICENSE'
    'vite' = 'LICENSE.md'
    '@tauri-apps/api' = 'LICENSE-MIT'
    '@tauri-apps/plugin-dialog' = 'LICENSE.spdx'
}
foreach ($name in ($jsDependencies.Keys | Sort-Object)) {
    $package = Join-Path 'node_modules' $name
    $manifest = Get-Content -LiteralPath (Join-Path $package 'package.json') -Raw | ConvertFrom-Json
    $license = Get-Content -LiteralPath (Join-Path $package $jsDependencies[$name]) -Raw
    $fileName = $name.TrimStart('@').Replace('/', '-') + '.txt'
    @("$name $($manifest.version)", '', $license) |
        Set-Content -LiteralPath (Join-Path $LicenseDirectory $fileName) -Encoding utf8
}

$sdkVersion = '1.0.3800.47'
$sdkPackage = Join-Path $ScratchDirectory 'webview2-sdk.nupkg'
$sdkUri = "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$sdkVersion/microsoft.web.webview2.$sdkVersion.nupkg"
Invoke-WebRequest -Uri $sdkUri -OutFile $sdkPackage -TimeoutSec 60
$sdk = [IO.Compression.ZipFile]::OpenRead($sdkPackage)
try {
    $loader = Join-Path $bindingsDirectory 'x64/WebView2LoaderStatic.lib'
    $stream = $sdk.GetEntry('build/native/x64/WebView2LoaderStatic.lib').Open()
    try {
        $sdkHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream))
    } finally {
        $stream.Dispose()
    }
    if ((Get-FileHash -LiteralPath $loader -Algorithm SHA256).Hash -ne $sdkHash) {
        throw 'The linked WebView2 loader differs from the SDK supplying the license.'
    }
    foreach ($file in 'LICENSE.txt', 'NOTICE.txt') {
        $output = Join-Path $LicenseDirectory "WebView2-SDK-$file"
        [IO.Compression.ZipFileExtensions]::ExtractToFile($sdk.GetEntry($file), $output)
    }
} finally {
    $sdk.Dispose()
}
