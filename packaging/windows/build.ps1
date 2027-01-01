# Puts the programs already built in an installer, output\visora-<version>-<arch>-setup.exe, with
# the DLLs they need. Run by `just windows-installer`. Needs Inno Setup (ISCC), found in PATH or
# where it installs, or given by the variable ISCC.
param(
    [Parameter(Mandatory)][ValidateSet('release', 'nightly')][string]$Variant,
    # As Rust names the processor.
    [Parameter(Mandatory)][ValidateSet('x86_64', 'aarch64')][string]$Arch,
    # As the user reads it: 26.12.1, or 26.12.1-nightly-1a2b3c4.
    [Parameter(Mandatory)][string]$Version,
    # The programs, without `.exe`.
    [Parameter(Mandatory)][string]$App,
    [Parameter(Mandatory)][string]$Server,
    # That of FFmpeg, with its DLLs in bin.
    [Parameter(Mandatory)][string]$FfmpegDir
)
$ErrorActionPreference = 'Stop'

$programs = "$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles
$iscc = @($env:ISCC; (Get-Command ISCC -ErrorAction SilentlyContinue).Source
    foreach ($folder in $programs) { foreach ($major in 7, 6) { "$folder\Inno Setup $major\ISCC.exe" } }
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) {
    throw 'cannot find Inno Setup: winget install --exact --id JRSoftware.InnoSetup'
}

# The C runtime of the compiler, which the programs and FFmpeg use, and which Windows does not have.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$msvcArch = if ($Arch -eq 'aarch64') { 'arm64' } else { 'x64' }
$runtime = & $vswhere -latest -products '*' -find "VC\Redist\MSVC\*\$msvcArch\Microsoft.VC*.CRT\vcruntime140.dll" |
    Select-Object -Last 1
if (-not $runtime) {
    throw "cannot find the C runtime for $msvcArch in the C++ Build Tools of Visual Studio"
}

# The numbers alone: 26.12.1.0.
$parts = @(($Version -split '-')[0] -split '\.') + '0', '0'
$numbers = $parts[0..3] -join '.'
# The name stays the same from one nightly to the next, for links to the latest.
$named = if ($Variant -eq 'nightly') { 'nightly' } else { $Version }
$output = Join-Path $PSScriptRoot 'output'

& $iscc /Qp "/DVariant=$Variant" "/DArch=$Arch" "/DVersion=$Version" "/DNumbers=$numbers" `
    "/DApp=$(Resolve-Path "$App.exe" | ForEach-Object { $_.Path -replace '\.exe$' })" `
    "/DServer=$(Resolve-Path "$Server.exe" | ForEach-Object { $_.Path -replace '\.exe$' })" `
    "/DLibraries=$(Join-Path $FfmpegDir 'bin')" "/DRuntime=$(Split-Path $runtime)" `
    "/DOutputDir=$output" "/DOutputBaseFilename=visora-$named-$Arch-setup" `
    (Join-Path $PSScriptRoot 'visora.iss')
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed: $LASTEXITCODE" }
Write-Output (Join-Path $output "visora-$named-$Arch-setup.exe")
