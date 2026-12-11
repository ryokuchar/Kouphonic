param()
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$private = Join-Path $root 'local-private/preserved'
$paths = @('dev/artifacts','dev/fixtures','dev/validation','dev/target','dev/tools','dev/research','dev/legacy-scripts','native/build-inputs/config','native/build-inputs/matched-runtime','native/build-inputs/opus-sdk','native/build-inputs/sdk','dev/cargo-home')
foreach ($relative in $paths) {
    $link = Join-Path $root $relative
    $destination = if ($relative -eq 'dev/cargo-home') { Join-Path $root 'local-private/build/cargo-home' } else { Join-Path $private $relative }
    if (-not (Test-Path -LiteralPath $destination -PathType Container)) { throw "Private input unavailable: $relative. Preserve or restore the private store first." }
    if (-not $destination.StartsWith($root + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw 'Private input escaped the installation root.' }
    $existing = Get-Item -LiteralPath $link -Force -ErrorAction SilentlyContinue
    if ($existing) {
        if ($existing.LinkType -ne 'Junction') { throw "Preserving existing non-junction: $link" }
        if ([IO.Path]::GetFullPath($existing.Target) -eq [IO.Path]::GetFullPath($destination)) { continue }
        # Remove only the directory junction, never its contents.
        Remove-Item -LiteralPath $link -Force
    }
    New-Item -ItemType Directory -Force (Split-Path -Parent $link) | Out-Null
    New-Item -ItemType Junction -Path $link -Target $destination | Out-Null
}
Write-Output 'Connected twelve destination-local private input directories.'
