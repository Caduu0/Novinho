# Mudar o cargo de alguém avisa as conexões abertas (RolesChanged) para atualizar o painel na hora.
# Precisa do servidor com seed-dev.ps1 (eduardo = dono, dani = membro).
param([string]$Base = "http://127.0.0.1:8080")
$ErrorActionPreference = "Stop"
function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json)) }
    Invoke-RestMethod @a
}
$pw = "senha-12345"
$edu = (Call POST /auth/login @{ username = "eduardo"; password = $pw }).token
$dan = (Call POST /auth/login @{ username = "dani"; password = $pw }).token
$ws = New-Object System.Net.WebSockets.ClientWebSocket
$ws.ConnectAsync([Uri]($Base.Replace("http", "ws") + "/gateway?token=$dan"), [Threading.CancellationToken]::None).Wait()
$buf = New-Object byte[] 65536
$seg = New-Object System.ArraySegment[byte] -ArgumentList @(, $buf)
$ws.ReceiveAsync($seg, [Threading.CancellationToken]::None).Wait()   # Ready
function Expect-Event($label) {
    for ($i = 0; $i -lt 10; $i++) {
        $t = $ws.ReceiveAsync($seg, [Threading.CancellationToken]::None)
        if (-not $t.Wait(5000)) { throw "sem evento RolesChanged ($label)" }
        if ([Text.Encoding]::UTF8.GetString($buf, 0, $t.Result.Count) -match "RolesChanged") { return }
    }
    throw "nao veio RolesChanged ($label)"
}
Call PUT /admin/users/dani/role @{ role = "admin" } $edu | Out-Null
Expect-Event "cargo base"
$perms = (Call GET /me/permissions $null $dan).perms
if (-not ($perms -contains "admin_panel")) { throw "dani deveria ter admin_panel" }
Call PUT /admin/users/dani/role @{ role = "member" } $edu | Out-Null
Expect-Event "volta a membro"
"ROLES LIVE OK"
