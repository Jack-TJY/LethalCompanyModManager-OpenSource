#requires -Version 7.3

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$repo = Split-Path -Parent $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
Push-Location -LiteralPath $repo
try {
    if (-not $IsWindows) { throw 'Build the Windows Alpha package on Windows.' }
    $null = Get-Command cargo-about -ErrorAction Stop
    pnpm exec tauri build --no-bundle --target $target '--' --locked
    $metadata = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
    $application = $metadata.packages | Where-Object name -eq 'lethal-company-mod-manager'
    $exe = Join-Path $metadata.target_directory "$target/release/$($application.name).exe"
    $output = Join-Path $repo 'target/portable'
    New-Item -ItemType Directory -Force -Path $output | Out-Null

    $scratch = [IO.Directory]::CreateTempSubdirectory('lcmm-portable-')
    try {
        $bundle = Join-Path $scratch.FullName 'bundle'
        $licenses = Join-Path $bundle 'licenses'
        New-Item -ItemType Directory -Path $licenses | Out-Null
        Copy-Item -LiteralPath $exe, (Join-Path $repo 'docs/portable/README.txt'), (Join-Path $repo 'LICENSE') -Destination $bundle
        & (Join-Path $PSScriptRoot 'portable-notices.ps1') -LicenseDirectory $licenses `
            -ScratchDirectory $scratch.FullName -Target $target

        $name = "LCMM-$($application.version)-windows-x64.zip"
        $archive = Join-Path $scratch.FullName $name
        [IO.Compression.ZipFile]::CreateFromDirectory($bundle, $archive, [IO.Compression.CompressionLevel]::Optimal, $false)
        if ((Get-Item -LiteralPath $archive).Length -gt 15MB) {
            throw 'The portable ZIP exceeds the 15 MiB Alpha target.'
        }
        $destination = Join-Path $output $name
        Move-Item -LiteralPath $archive -Destination $destination -Force
        Get-Item -LiteralPath $destination | Select-Object FullName, Length
    } finally {
        $scratchTarget = (Resolve-Path -LiteralPath $scratch.FullName).Path
        $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
        if ($scratchTarget.StartsWith($tempRoot, [StringComparison]::OrdinalIgnoreCase) -and
            (Split-Path -Leaf $scratchTarget) -like 'lcmm-portable-*') {
            Remove-Item -LiteralPath $scratchTarget -Recurse -Force
        }
    }
} finally {
    Pop-Location
}
