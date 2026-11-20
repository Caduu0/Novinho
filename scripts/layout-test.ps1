# Testa mover/desconectar pessoas da call, reordenar canais/categorias e excluir categoria.
# Precisa do servidor com seed-dev.ps1 (eduardo=dono, bia=admin, carlos/dani=membros).
param([string]$Base = "http://127.0.0.1:8080")
$ErrorActionPreference = "Stop"
function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json)) }
    Invoke-RestMethod @a
}
function Expect-Fail($code, [scriptblock]$f) {
    try { & $f; throw "esperava falha $code" } catch {
        if ($_.Exception.Response.StatusCode.value__ -ne $code) { throw "esperava $code, veio: $_" }
    }
}
$pw = "senha-12345"
$ed = (Call POST /auth/login @{ username = "eduardo"; password = $pw }).token
$bia = (Call POST /auth/login @{ username = "bia"; password = $pw }).token
$car = (Call POST /auth/login @{ username = "carlos"; password = $pw }).token
$g = (Call GET /guilds $null $ed)[0]
$chs = Call GET "/guilds/$($g.id)/channels" $null $ed
$voz = @($chs | Where-Object { $_.kind -eq "voice" })
$extra = Call POST "/guilds/$($g.id)/channels" @{ name = "Voz 2"; kind = "voice"; category_id = $voz[0].category_id } $ed

# --- moderar a call ---
Call PUT /voice/state @{ channel_id = $voz[0].id } $car | Out-Null
Expect-Fail 403 { Call POST /voice/move @{ username = "carlos"; channel_id = $null } $car }          # membro não pode
Call POST /voice/move @{ username = "carlos"; channel_id = $extra.id } $bia | Out-Null              # admin move
$vs = Call GET "/guilds/$($g.id)/voice-states" $null $ed
if (-not ($vs | Where-Object { $_.user.username -eq "carlos" -and $_.channel_id -eq $extra.id })) { throw "carlos deveria estar na Voz 2" }
Expect-Fail 403 { Call POST /voice/move @{ username = "eduardo"; channel_id = $null } $bia }       # admin não mexe no dono
Call POST /voice/move @{ username = "carlos"; channel_id = $null } $bia | Out-Null
if (Call GET "/guilds/$($g.id)/voice-states" $null $ed | Where-Object { $_.user.username -eq "carlos" }) { throw "carlos deveria ter saído" }
Expect-Fail 409 { Call POST /voice/move @{ username = "carlos"; channel_id = $null } $bia }          # já não está na call
"mover/desconectar da call: ok (só com permissão; admin não mexe no dono)"

# --- reordenar canais e categorias ---
Expect-Fail 403 { Call PUT "/channels/$($extra.id)/move" @{ category_id = $null; position = 0 } $car }
$cats = Call GET "/guilds/$($g.id)/categories" $null $ed
$first = $cats[0]; $last = $cats[$cats.Count - 1]
Call PUT "/categories/$($last.id)/move" @{ position = 0 } $bia | Out-Null
$cats2 = Call GET "/guilds/$($g.id)/categories" $null $ed
if ($cats2[0].id -ne $last.id) { throw "categoria deveria ir para o topo" }
Call PUT "/channels/$($extra.id)/move" @{ category_id = $first.id; position = 0 } $bia | Out-Null
$ch2 = Call GET "/guilds/$($g.id)/channels" $null $ed
$m = $ch2 | Where-Object { $_.id -eq $extra.id }
if ($m.category_id -ne $first.id -or $m.position -ne 0) { throw "canal deveria estar no topo de $($first.id)" }
"reordenar: ok"

# --- excluir categoria (leva os canais junto) ---
$nova = Call POST "/guilds/$($g.id)/categories" @{ name = "Temporaria" } $ed
$c1 = Call POST "/guilds/$($g.id)/channels" @{ name = "tmp"; kind = "text"; category_id = $nova.id } $ed
Expect-Fail 403 { Call DELETE "/categories/$($nova.id)" $null $car }
Call DELETE "/categories/$($nova.id)" $null $bia | Out-Null
if ((Call GET "/guilds/$($g.id)/categories" $null $ed) | Where-Object { $_.id -eq $nova.id }) { throw "categoria deveria sumir" }
if ((Call GET "/guilds/$($g.id)/channels" $null $ed) | Where-Object { $_.id -eq $c1.id }) { throw "canal da categoria deveria sumir" }
Call DELETE "/channels/$($extra.id)" $null $ed | Out-Null
"excluir categoria: ok"
"LAYOUT OK"
