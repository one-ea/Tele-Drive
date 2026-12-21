[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$DataDir,
    [Parameter(Mandatory = $true)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $DataDir).Path
$categories = [ordered]@{
    local_blobs = 'blobs'
    telegram_database = 'telegram/database'
    telegram_files = 'telegram/files'
    upload_staging = 'telegram/staging'
    download_recovery = 'telegram/downloads'
}
$measurements = [ordered]@{}
foreach ($entry in $categories.GetEnumerator()) {
    $path = Join-Path $root $entry.Value
    [long]$bytes = 0
    [long]$count = 0
    if (Test-Path -LiteralPath $path) {
        # Reparse points may refer outside the experiment and are not followed.
        $directories = [System.Collections.Generic.Stack[string]]::new()
        $directories.Push($path)
        while ($directories.Count -gt 0) {
            foreach ($item in Get-ChildItem -LiteralPath $directories.Pop() -Force) {
                if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) { continue }
                if ($item.PSIsContainer) { $directories.Push($item.FullName) }
                else { $bytes += $item.Length; $count++ }
            }
        }
    }
    $measurements[$entry.Key] = [ordered]@{ files = $count; logical_bytes = $bytes }
}
$report = [ordered]@{
    version = 1
    observed_at_utc = [DateTime]::UtcNow.ToString('o')
    measurement = 'logical_file_lengths'
    peak_observed = $false
    categories = $measurements
}
$json = $report | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText([System.IO.Path]::GetFullPath($OutputPath), $json)
$json
