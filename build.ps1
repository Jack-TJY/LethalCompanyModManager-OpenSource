#requires -Version 7.3

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if (-not $IsWindows) { throw 'Run this build on Windows with the Rust MSVC toolchain.' }

Push-Location -LiteralPath $PSScriptRoot
try {
    $target = 'x86_64-pc-windows-msvc'
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    pnpm install --frozen-lockfile
    pnpm exec tauri build --no-bundle --target $target '--' --locked
    Get-Item -LiteralPath (Join-Path $metadata.target_directory "$target/release/lethal-company-mod-manager.exe")
} finally {
    Pop-Location
}
