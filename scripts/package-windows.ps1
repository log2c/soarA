param(
    [ValidateSet('ratatui', 'gpui-kit')]
    [string]$Variant = 'ratatui',
    [switch]$NoBuild
)
$ErrorActionPreference = 'Stop'
$ProjectRoot = Split-Path -Parent $PSScriptRoot
$RustTarget = 'x86_64-pc-windows-msvc'
$Manifest = Get-Content -Raw (Join-Path $ProjectRoot 'Cargo.toml')
$Version = [regex]::Match($Manifest, '(?m)^version = "([^"]+)"').Groups[1].Value
if (!$Version) { throw 'Workspace version was not found.' }
if (!$NoBuild) {
    $BuildArgs = @('--manifest-path', (Join-Path $ProjectRoot 'Cargo.toml'), '--release', '-p', 'soara', '--locked', '--target', $RustTarget)
    if ($Variant -eq 'gpui-kit') { $BuildArgs += @('--no-default-features', '--features', 'ui-gpui-kit') }
    & cargo build @BuildArgs
    if ($LASTEXITCODE -ne 0) { throw 'Cargo build failed.' }
}
$Executable = Join-Path $ProjectRoot "target/$RustTarget/release/soara.exe"
if (!(Test-Path $Executable)) { throw "Executable is missing: $Executable" }
$VariantMetadata = New-TemporaryFile
try {
    # GUI-subsystem programs may return before PowerShell sets LASTEXITCODE.
    # Wait for the actual process before reading its metadata file or exit code.
    $ProbeArgs = @('--write-build-variant', ('"' + $VariantMetadata.FullName + '"'))
    $Probe = Start-Process -FilePath $Executable -ArgumentList $ProbeArgs -Wait -PassThru -WindowStyle Hidden
    if ($Probe.ExitCode -ne 0) { throw "Could not inspect the built UI variant (exit $($Probe.ExitCode))." }
    $BuiltVariant = (Get-Content -Raw $VariantMetadata.FullName).Trim()
    if ($BuiltVariant -ne $Variant) {
        throw "Built UI variant '$BuiltVariant' does not match requested variant '$Variant'."
    }
}
finally {
    Remove-Item -Force $VariantMetadata.FullName -ErrorAction SilentlyContinue
}
$PackageRoot = Join-Path $ProjectRoot 'target/package'
New-Item -ItemType Directory -Force -Path $PackageRoot | Out-Null
$Stage = Join-Path $PackageRoot ('windows-' + [guid]::NewGuid().ToString('N'))
$Bundle = Join-Path $Stage 'SoarA'
New-Item -ItemType Directory -Path $Bundle | Out-Null
Copy-Item $Executable (Join-Path $Bundle 'SoarA.exe')
Copy-Item (Join-Path $ProjectRoot 'LICENSE') (Join-Path $Bundle 'LICENSE')
Copy-Item (Join-Path $ProjectRoot 'crates/tdx/LICENSE') (Join-Path $Bundle 'gotdx-LICENSE.txt')
Copy-Item (Join-Path $ProjectRoot 'assets/icons/icon-runtime.png') (Join-Path $Bundle 'icon-runtime.png')
Copy-Item (Join-Path $ProjectRoot 'assets/icons/tray-runtime.png') (Join-Path $Bundle 'tray-runtime.png')
$Label = if ($env:SOARA_TAG) { $env:SOARA_TAG } else { 'v' + $Version }
$Label = $Label -replace '[^A-Za-z0-9._-]', '-'
$Archive = Join-Path $PackageRoot "SoarA-windows-$Variant-release-$Label-x86_64.zip"
if (Test-Path $Archive) { throw "Archive already exists: $Archive" }
Compress-Archive -Path $Bundle -DestinationPath $Archive -CompressionLevel Optimal
Write-Output "Bundle: $Bundle"
Write-Output "Archive: $Archive"
