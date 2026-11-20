# Mede RAM e CPU do Discord por N segundos (só leitura, não altera nada).
# Uso: .\measure-discord.ps1 -Seconds 300 -Label ocioso
# FPS: medir à parte com CapFrameX/PresentMon (jogo sem Discord vs com Discord em call).
param([int]$Seconds = 300, [string]$Label = "ocioso", [int]$IntervalSec = 5)

$logical = [Environment]::ProcessorCount
$out = Join-Path $PSScriptRoot "discord-$Label.csv"
$prev = @{}
$rows = @()
$end = (Get-Date).AddSeconds($Seconds)

while ((Get-Date) -lt $end) {
    $procs = Get-Process -Name Discord -ErrorAction SilentlyContinue
    if (-not $procs) { Write-Warning "Discord não está rodando."; break }
    $cpuNow = ($procs | Measure-Object CPU -Sum).Sum
    $ws = ($procs | Measure-Object WorkingSet64 -Sum).Sum / 1MB
    $priv = ($procs | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB
    $t = Get-Date
    if ($prev.Count) {
        $dt = ($t - $prev.t).TotalSeconds
        $cpuPct = (($cpuNow - $prev.cpu) / $dt) / $logical * 100
        $rows += [pscustomobject]@{ t = $t.ToString("HH:mm:ss"); procs = $procs.Count
            ram_ws_mb = [math]::Round($ws,1); ram_priv_mb = [math]::Round($priv,1); cpu_pct = [math]::Round($cpuPct,2) }
    }
    $prev = @{ t = $t; cpu = $cpuNow }
    Start-Sleep -Seconds $IntervalSec
}

$rows | Export-Csv $out -NoTypeInformation
if ($rows) {
    $m = $rows | Measure-Object ram_ws_mb, ram_priv_mb, cpu_pct -Average -Maximum
    "{0}: {1} amostras | RAM ws média {2:N0} MB (máx {3:N0}) | privada média {4:N0} MB | CPU média {5:N2}% (máx {6:N2}%)" -f `
        $Label, $rows.Count, $m[0].Average, $m[0].Maximum, $m[1].Average, $m[2].Average, $m[2].Maximum
}
