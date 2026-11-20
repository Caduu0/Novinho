# Semeia o servidor local de desenvolvimento e deixa a sessao do "eduardo" salva para o app abrir logado.
param([string]$Base = "http://127.0.0.1:8080")
$ErrorActionPreference = "Stop"
function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json)) }
    Invoke-RestMethod @a
}
$pw = "senha-12345"
$e = Call POST /auth/register @{ username = "eduardo"; password = $pw; email = "eduardo@t.test"; invite = "boot" }
Call PATCH /me @{ display_name = "Eduardo Silva Souza" } $e.token | Out-Null
$g = Call POST /guilds @{ name = "Amigos do Novinho" } $e.token
$gi = Call POST "/guilds/$($g.id)/invites" @{ uses = 10 } $e.token
$people = @("bia", "carlos", "dani")
$toks = @{}
foreach ($n in $people) {
    $inv = Call POST /admin/invites @{ uses = 1 } $e.token
    $r = Call POST /auth/register @{ username = $n; password = $pw; email = "$n@t.test"; invite = $inv.code }
    Call POST "/invites/$($gi.code)/join" $null $r.token | Out-Null
    $toks[$n] = $r.token
}
Call PUT "/admin/users/bia/role" @{ role = "admin" } $e.token | Out-Null
$chs = Call GET "/guilds/$($g.id)/channels" $null $e.token
$geral = $chs | Where-Object name -eq geral
$voz = $chs | Where-Object kind -eq voice
$cat = Call POST "/guilds/$($g.id)/categories" @{ name = "Jogos" } $e.token
Call POST "/guilds/$($g.id)/channels" @{ name = "minecraft"; kind = "text"; category_id = $cat.id } $e.token | Out-Null
Call POST "/guilds/$($g.id)/channels" @{ name = "Sala de jogo"; kind = "voice"; category_id = $cat.id } $e.token | Out-Null
Call POST "/channels/$($geral.id)/messages" @{ content = "fala galera, bora jogar hoje?" } $toks["bia"] | Out-Null
Call POST "/channels/$($geral.id)/messages" @{ content = "bora! chamo no voz em 5 min" } $e.token | Out-Null
Call POST "/channels/$($geral.id)/messages" @{ content = "uma mensagem bem comprida para testar a quebra de linha: Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua." } $toks["carlos"] | Out-Null
# bia e carlos ficam online (processo segurando o websocket) e bia entra em voz
Call PUT /voice/state @{ channel_id = $voz.id } $toks["bia"] | Out-Null
$hold = @"
`$ErrorActionPreference='Stop'
foreach (`$t in @('$($toks["bia"])','$($toks["carlos"])')) {
  `$w=[System.Net.WebSockets.ClientWebSocket]::new()
  `$w.ConnectAsync([Uri]('ws://127.0.0.1:8080/gateway?token='+`$t),[Threading.CancellationToken]::None).Wait()
  `$global:ws += ,`$w
}
Start-Sleep 1800
"@
Set-Content "$env:TEMP\hold-ws.ps1" $hold -Encoding utf8
Get-Process powershell -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -eq "" -and $_.CommandLine -match "hold-ws" } | Out-Null
Start-Process powershell -WindowStyle Hidden -ArgumentList "-NoProfile","-File","$env:TEMP\hold-ws.ps1"
# sessao salva para o app
$dir = Join-Path $env:APPDATA "Novinho"; New-Item -ItemType Directory -Force $dir | Out-Null
[IO.File]::WriteAllText((Join-Path $dir "session.json"), (@{ server = $Base; token = $e.token } | ConvertTo-Json -Compress))
"semeado: guild $($g.id); convite $($gi.code)"
