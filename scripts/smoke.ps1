# Teste de fumaça da API (precisa do servidor rodando em $Base, banco vazio e BOOTSTRAP_INVITE=boot).
param([string]$Base = "http://127.0.0.1:8080")
$ErrorActionPreference = "Stop"
function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $args2 = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json" }
    if ($body) { $args2.Body = ($body | ConvertTo-Json) }
    Invoke-RestMethod @args2
}
function Expect-Fail($code, [scriptblock]$f) {
    try { & $f; throw "esperava falha $code" } catch {
        if ($_.Exception.Response.StatusCode.value__ -ne $code) { throw "esperava $code, veio: $_" }
    }
}
$pw = "senha-12345"

# --- 1º usuário (convite inicial) vira admin ---
$u = "ana" + (Get-Random -Maximum 9999)
$a = Call POST /auth/register @{ username = $u; password = $pw; invite = "boot" }
if (-not $a.user.is_admin) { throw "primeiro usuário deveria ser admin" }
"1º usuário é admin"
Expect-Fail 400 { Call POST /auth/register @{ username = "x$u"; password = $pw; invite = "boot" } }
Expect-Fail 401 { Call POST /auth/login @{ username = $u; password = "errada" } }

# --- só admin cria convite de conta ---
$ai = Call POST /admin/invites @{ uses = 1 } $a.token
$b = Call POST /auth/register @{ username = "bia$(Get-Random -Maximum 9999)"; password = $pw; invite = $ai.code }
if ($b.user.is_admin) { throw "bia não deveria ser admin" }
"admin criou convite de conta; bia registrou (não-admin)"
Expect-Fail 403 { Call POST /admin/invites @{ uses = 1 } $b.token }
"não-admin não gera convite de conta: 403 ok"

# --- convite de servidor NÃO cria conta ---
$g = Call POST /guilds @{ name = "Amigos" } $a.token
$gi = Call POST "/guilds/$($g.id)/invites" @{ uses = 3 } $a.token
Expect-Fail 400 { Call POST /auth/register @{ username = "intruso"; password = $pw; invite = $gi.code } }
"convite de servidor não cria conta: 400 ok"
# e convite de conta não entra em servidor
Expect-Fail 400 { Call POST "/invites/$($ai.code)/join" $null $b.token }

# --- bia (já tem conta) entra no servidor; qualquer membro convida ---
Call POST "/invites/$($gi.code)/join" $null $b.token | Out-Null
"bia entrou no servidor via convite de servidor"
$bi = Call POST "/guilds/$($g.id)/invites" @{ uses = 1 } $b.token
"bia (membro comum) gerou convite de servidor"
$ai2 = Call POST /admin/invites @{ uses = 1 } $a.token
$c = Call POST /auth/register @{ username = "caio$(Get-Random -Maximum 9999)"; password = $pw; invite = $ai2.code }
Call POST "/invites/$($bi.code)/join" $null $c.token | Out-Null
"caio (conta criada por admin) entrou pelo convite da bia"

# --- quem não é membro não convida ---
$other = Call POST /guilds @{ name = "Privada" } $a.token
Expect-Fail 404 { Call POST "/guilds/$($other.id)/invites" @{ uses = 1 } $b.token }
"não-membro não gera convite de servidor: 404 ok"

# --- promover admin ---
Call PUT "/admin/users/$($b.user.username)/admin" @{ admin = $true } $a.token | Out-Null
Call POST /admin/invites @{ uses = 1 } $b.token | Out-Null
"bia promovida a admin e agora gera convite de conta"
Expect-Fail 403 { Call PUT "/admin/users/$($c.user.username)/admin" @{ admin = $true } $c.token }

# --- tempo real + histórico ---
$text = (Call GET "/guilds/$($g.id)/channels" $null $a.token) | Where-Object kind -eq text
$ws = [System.Net.WebSockets.ClientWebSocket]::new()
$ws.ConnectAsync([Uri]("ws" + $Base.Substring(4) + "/gateway?token=$($b.token)"), [Threading.CancellationToken]::None).Wait()
$buf = New-Object byte[] 65536
$null = $ws.ReceiveAsync($buf, [Threading.CancellationToken]::None).Result
Call POST "/channels/$($text.id)/messages" @{ content = "oi bia" } $a.token | Out-Null
$task = $ws.ReceiveAsync($buf, [Threading.CancellationToken]::None)
if (-not $task.Wait(5000)) { throw "WS não recebeu MessageCreate" }
$txt = [Text.Encoding]::UTF8.GetString($buf, 0, $task.Result.Count)
if ($txt -notmatch "MessageCreate" -or $txt -notmatch "oi bia") { throw "evento inesperado" }
"ws recebeu MessageCreate em tempo real"
$hist = Call GET "/channels/$($text.id)/messages" $null $b.token
"histórico: $($hist.Count) msg"
"OK"
