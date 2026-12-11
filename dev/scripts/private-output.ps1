# Validate lexical output paths before any directory creation or link resolution.
function Get-KouphonicPrivateOutput {
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][ValidateSet('build','verification','fixture-maps','native-builds')][string]$Area,
        [switch]$AllowRoot,
        [switch]$Fresh
    )
    $projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
    foreach ($rawComponent in $Path.Replace('/', '\').Split('\')) {
        if ($rawComponent -notin @('', '.', '..') -and
            ($rawComponent.EndsWith('.') -or $rawComponent.EndsWith(' '))) {
            throw "Unsafe Windows output component: $rawComponent"
        }
    }
    $outputPath = [IO.Path]::GetFullPath($Path)
    $areaRoot = Join-Path $projectRoot "local-private/$Area"
    if (($outputPath -ne $areaRoot -or -not $AllowRoot) -and
        -not $outputPath.StartsWith($areaRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Output must stay below local-private/$Area"
    }
    $relative = [IO.Path]::GetRelativePath($projectRoot, $outputPath)
    foreach ($component in $relative.Split([IO.Path]::DirectorySeparatorChar)) {
        if ($component.EndsWith('.') -or $component.EndsWith(' ') -or
            $component -match '[<>:"|?*\x00-\x1f]' -or
            $component -match '^(?i:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)') {
            throw "Unsafe Windows output component: $component"
        }
    }
    $probe = $outputPath
    while ($probe) {
        $item = Get-Item -LiteralPath $probe -Force -ErrorAction SilentlyContinue
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Reparse point in output path: $probe"
        }
        $parent = [IO.Path]::GetDirectoryName($probe)
        if ($parent -eq $probe) { break }
        $probe = $parent
    }
    if ($Fresh -and (Test-Path -LiteralPath $outputPath)) { throw "Fresh output required: $outputPath" }
    return $outputPath
}
