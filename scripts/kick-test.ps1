# Desativar uma conta derruba o WebSocket aberto (SessionEnded) e impede reconectar.
# Precisa do servidor com seed-dev.ps1 (dani = membro, bia = admin).
param([string]$Base = "http://127.0.0.1:8080")
$ErrorActionPreference = "Stop"
function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json)) }
    Invoke-RestMethod @a
}
$pw = "senha-12345"
$bia = (Call POST /auth/login @{ username = "bia"; password = $pw }).token
$dan = (Call POST /auth/login @{ username = "dani"; password = $pw }).token
$ws = New-Object System.Net.WebSockets.ClientWebSocket
$ws.ConnectAsync([Uri]($Base.Replace("http", "ws") + "/gateway?token=$dan"), [Threading.CancellationToken]::None).Wait()
$buf = New-Object byte[] 65536
$seg = New-Object System.ArraySegment[byte] -ArgumentList @(, $buf)
$ws.ReceiveAsync($seg, [Threading.CancellationToken]::None).Wait()   # Ready
Call PUT /admin/users/dani/disabled @{ disabled = $true } $bia | Out-Null
$got = $false
for ($i = 0; $i -lt 10 -and -not $got; $i++) {
    $t = $ws.ReceiveAsync($seg, [Threading.CancellationToken]::None)
    if (-not $t.Wait(5000)) { throw "conexão não recebeu nada após desativar" }
    if ([Text.Encoding]::UTF8.GetString($buf, 0, $t.Result.Count) -match "SessionEnded") { $got = $true }
}
if (-not $got) { throw "não veio SessionEnded" }
$t2 = $ws.ReceiveAsync($seg, [Threading.CancellationToken]::None)
try { $null = $t2.Wait(5000) } catch {}
if ($ws.State -eq "Open") { throw "conexão deveria estar fechada" }
Call PUT /admin/users/dani/disabled @{ disabled = $false } $bia | Out-Null
"KICK OK"
