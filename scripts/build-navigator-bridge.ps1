#requires -Version 7.3
<#
.SYNOPSIS
Builds the Navigator Bridge companion plugin (M2-09) against a local Lethal Company install.

.DESCRIPTION
Game and BepInEx assemblies are only referenced, never copied into the repository or the output.
Pass -ProfileDirectory to also copy the built DLL into a manager profile's runtime for testing,
for example data\profiles\<profile id>.
#>
param(
    [string]$GameDirectory = $env:LETHAL_COMPANY_DIR,
    [string]$BepInExCore,
    [string]$ProfileDirectory
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$repo = Split-Path -Parent $PSScriptRoot
$project = Join-Path $repo 'game-plugin/NavigatorBridge/NavigatorBridge.csproj'
if (-not $GameDirectory) {
    throw 'Pass -GameDirectory or set LETHAL_COMPANY_DIR to the Lethal Company install folder.'
}
if (-not $BepInExCore) {
    $candidates = @(Join-Path $GameDirectory 'BepInEx/core')
    if ($ProfileDirectory) { $candidates = @(Join-Path $ProfileDirectory 'runtime/BepInEx/core') + $candidates }
    $BepInExCore = $candidates | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'BepInEx.dll') } | Select-Object -First 1
    if (-not $BepInExCore) { throw 'No BepInEx core folder found. Pass -BepInExCore.' }
}

dotnet build $project -c Release -nologo "-p:LethalCompanyDir=$GameDirectory" "-p:BepInExCoreDir=$BepInExCore"
$dll = Join-Path $repo 'game-plugin/NavigatorBridge/bin/Release/netstandard2.1/LCMM.NavigatorBridge.dll'

if ($ProfileDirectory) {
    $plugins = Join-Path $ProfileDirectory 'runtime/BepInEx/plugins/LCMM-NavigatorBridge'
    New-Item -ItemType Directory -Force -Path $plugins | Out-Null
    Copy-Item -LiteralPath $dll -Destination $plugins -Force
    Write-Host 'Copied the plugin into the profile runtime.'
}
Write-Host "Built $dll"
