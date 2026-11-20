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
$a = Call POST /auth/register @{ username = $u; password = $pw; email = "e$(Get-Random)@t.test"; invite = "boot" }
if ($a.user.role -ne "owner") { throw "primeiro usuário deveria ser dono" }
"1º usuário é dono"
Expect-Fail 400 { Call POST /auth/register @{ username = "x$u"; password = $pw; email = "e$(Get-Random)@t.test"; invite = "boot" } }
Expect-Fail 401 { Call POST /auth/login @{ username = $u; password = "errada" } }

# --- só admin cria convite de conta ---
$ai = Call POST /admin/invites @{ uses = 1 } $a.token
$b = Call POST /auth/register @{ username = "bia$(Get-Random -Maximum 9999)"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $ai.code }
if ($b.user.role -ne "member") { throw "bia deveria ser membro" }
"dono criou convite de conta; bia registrou (membro)"
Expect-Fail 403 { Call POST /admin/invites @{ uses = 1 } $b.token }
"não-admin não gera convite de conta: 403 ok"

# --- convite de servidor NÃO cria conta ---
$g = Call POST /guilds @{ name = "Amigos" } $a.token
$gi = Call POST "/guilds/$($g.id)/invites" @{ uses = 3 } $a.token
Expect-Fail 400 { Call POST /auth/register @{ username = "intruso"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $gi.code } }
"convite de servidor não cria conta: 400 ok"
# e convite de conta não entra em servidor
Expect-Fail 400 { Call POST "/invites/$($ai.code)/join" $null $b.token }

# --- bia (já tem conta) entra no servidor; qualquer membro convida ---
Call POST "/invites/$($gi.code)/join" $null $b.token | Out-Null
"bia entrou no servidor via convite de servidor"
$bi = Call POST "/guilds/$($g.id)/invites" @{ uses = 1 } $b.token
"bia (membro comum) gerou convite de servidor"
$ai2 = Call POST /admin/invites @{ uses = 1 } $a.token
$c = Call POST /auth/register @{ username = "caio$(Get-Random -Maximum 9999)"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $ai2.code }
Call POST "/invites/$($bi.code)/join" $null $c.token | Out-Null
"caio (conta criada por admin) entrou pelo convite da bia"

# --- quem não é membro não convida ---
$other = Call POST /guilds @{ name = "Privada" } $a.token
Expect-Fail 404 { Call POST "/guilds/$($other.id)/invites" @{ uses = 1 } $b.token }
"não-membro não gera convite de servidor: 404 ok"

# --- cargos: dono > admin > membro ---
Expect-Fail 403 { Call PUT "/admin/users/$($b.user.username)/role" @{ role = "admin" } $c.token }   # membro não promove
Call PUT "/admin/users/$($b.user.username)/role" @{ role = "admin" } $a.token | Out-Null           # dono promove
Call POST /admin/invites @{ uses = 1 } $b.token | Out-Null
"dono promoveu bia a admin; admin gera convite de conta"
Expect-Fail 403 { Call PUT "/admin/users/$($c.user.username)/role" @{ role = "admin" } $b.token }   # admin não promove
Expect-Fail 403 { Call DELETE "/admin/users/$($u)" $null $b.token }                                  # admin não remove dono
$ai3 = Call POST /admin/invites @{ uses = 1 } $a.token
$d = Call POST /auth/register @{ username = "dani$(Get-Random -Maximum 9999)"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $ai3.code }
$ai4 = Call POST /admin/invites @{ uses = 1 } $a.token
$e = Call POST /auth/register @{ username = "edu$(Get-Random -Maximum 9999)"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $ai4.code }
Call PUT "/admin/users/$($e.user.username)/role" @{ role = "admin" } $a.token | Out-Null
Expect-Fail 403 { Call DELETE "/admin/users/$($e.user.username)" $null $b.token }                    # admin não remove admin
Expect-Fail 403 { Call GET "/admin/users" $null $d.token }                                           # membro não lista contas
Call DELETE "/admin/users/$($d.user.username)" $null $b.token | Out-Null                             # admin remove membro
"admin remove membro; não remove admin nem dono"
# membro gerencia só a si mesmo
$me2 = Call PATCH /me @{ display_name = "Caio Novo" } $c.token
if ($me2.display_name -ne "Caio Novo") { throw "membro deveria poder trocar o próprio nome" }
Call PUT /me/password @{ current = $pw; new = "outra-senha-99" } $c.token | Out-Null
Expect-Fail 401 { Call GET /me $null $c.token }   # sessões derrubadas após trocar senha
"membro troca o próprio nome e senha"
# dono: define outro dono; rebaixa a si mesmo só se sobrar dono
Expect-Fail 409 { Call PUT "/admin/users/$u/role" @{ role = "member" } $a.token }   # único dono
Call PUT "/admin/users/$($e.user.username)/role" @{ role = "owner" } $a.token | Out-Null
Call PUT "/admin/users/$u/role" @{ role = "admin" } $a.token | Out-Null              # agora pode
Call PUT "/admin/users/$u/role" @{ role = "owner" } $e.token | Out-Null              # novo dono devolve
"dono define outros donos; sempre sobra um"

# --- categorias de canais ---
$cats = Call GET "/guilds/$($g.id)/categories" $null $a.token
if ($cats.Count -ne 2 -or $cats[0].name -ne "Canais de texto" -or $cats[1].name -ne "Canais de voz") { throw "categorias padrão erradas" }
$chs = Call GET "/guilds/$($g.id)/channels" $null $a.token
$geral = $chs | Where-Object name -eq geral
if ($geral.category_id -ne $cats[0].id) { throw "#geral deveria estar em Canais de texto" }
Expect-Fail 403 { Call POST "/guilds/$($g.id)/categories" @{ name = "Jogos" } $b.token }
$jogos = Call POST "/guilds/$($g.id)/categories" @{ name = "Jogos" } $a.token
$novo = Call POST "/guilds/$($g.id)/channels" @{ name = "minecraft"; kind = "text"; category_id = $jogos.id } $a.token
if ($novo.category_id -ne $jogos.id) { throw "canal novo deveria estar em Jogos" }
Expect-Fail 400 { Call POST "/guilds/$($g.id)/channels" @{ name = "x"; kind = "text"; category_id = 123 } $a.token }
"categorias: padrão, criar (só admin do servidor), canal em categoria"

# --- presença online e estado de voz ---
function Open-Ws($tok) {
    $w = [System.Net.WebSockets.ClientWebSocket]::new()
    $w.ConnectAsync([Uri]("ws" + $Base.Substring(4) + "/gateway?token=$tok"), [Threading.CancellationToken]::None).Wait()
    $bf = New-Object byte[] 65536
    $null = $w.ReceiveAsync($bf, [Threading.CancellationToken]::None).Result   # Ready
    $w
}
function Close-Ws($w) { try { $w.CloseAsync([System.Net.WebSockets.WebSocketCloseStatus]::NormalClosure, "", [Threading.CancellationToken]::None).Wait() } catch { }; $w.Abort(); Start-Sleep -Milliseconds 700 }
function Is-Online($tok, $uname) { ((Call GET "/guilds/$($g.id)/members" $null $tok) | Where-Object { $_.user.username -eq $uname }).online }
$bUser = $b.user.username
if (Is-Online $a.token $bUser) { throw "bia deveria estar offline sem conexão" }
$wsb = Open-Ws $b.token
if (-not (Is-Online $a.token $bUser)) { throw "bia deveria estar online com conexão" }
$wsb2 = Open-Ws $b.token
Close-Ws $wsb2
if (-not (Is-Online $a.token $bUser)) { throw "bia deveria seguir online com 1 conexão restante" }
$voz = (Call GET "/guilds/$($g.id)/channels" $null $a.token) | Where-Object kind -eq voice
Call PUT /voice/state @{ channel_id = $voz.id } $b.token | Out-Null
$vs = Call GET "/guilds/$($g.id)/voice-states" $null $a.token
if (@($vs).Count -ne 1 -or $vs[0].user.username -ne $bUser -or $vs[0].channel_id -ne $voz.id) { throw "voice-states deveria listar bia" }
$oi = Call POST /admin/invites @{ uses = 1 } $a.token
$out = Call POST /auth/register @{ username = "fora$(Get-Random -Maximum 9999)"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $oi.code }
Expect-Fail 404 { Call PUT /voice/state @{ channel_id = $voz.id } $out.token }
Expect-Fail 404 { Call GET "/guilds/$($g.id)/voice-states" $null $out.token }
Expect-Fail 400 { Call PUT /voice/state @{ channel_id = ((Call GET "/guilds/$($g.id)/channels" $null $a.token) | Where-Object name -eq geral).id } $b.token }
Close-Ws $wsb
if (Is-Online $a.token $bUser) { throw "bia deveria ficar offline ao fechar a última conexão" }
$vs = Call GET "/guilds/$($g.id)/voice-states" $null $a.token
if (@($vs).Count -ne 0) { throw "voz deveria ser limpa quando a conexão cai" }
"presença: online/offline, 2 conexões, voz entra/limpa ao cair, outsider 404, canal de texto 400"

# --- audit log (Marco 2) ---
Expect-Fail 403 { Call GET "/admin/logs" $null $out.token }
$logs = Call GET "/admin/logs?limit=200" $null $a.token
$acts = @($logs | ForEach-Object { $_.action })
foreach ($need in "register","invite_create","invite_use","role_change","guild_create","guild_join","channel_create","user_delete") {
    if ($acts -notcontains $need) { throw "audit_log sem a acao $need (tem: $($acts | Select-Object -Unique))" }
}
try { Call POST /auth/login @{ username = $u; password = "senha-errada-xyz" } } catch { }
$logs = Call GET "/admin/logs?action=login_fail" $null $a.token
if (@($logs).Count -lt 1) { throw "login_fail nao registrado" }
if (($logs | ConvertTo-Json -Depth 5) -match "senha-errada-xyz") { throw "senha tentada vazou no log" }
$old = Call GET "/admin/logs?limit=1&before=1" $null $a.token
if (@($old).Count -ne 0) { throw "pagina alem do fim deveria vir vazia" }
$pag = Call GET "/admin/logs?limit=2" $null $a.token
$pag2 = Call GET "/admin/logs?limit=2&before=$($pag[1].id)" $null $a.token
if (@($pag2).Count -lt 1 -or $pag2[0].id -ge $pag[1].id) { throw "paginacao por before incorreta" }
"audit_log: acoes registradas, 403 p/ membro, filtro, paginacao, sem vazar senha"

# --- painel admin: visao geral, servidores, convites (Marco 2) ---
$ai3 = Call POST /admin/invites @{ uses = 1 } $a.token
$adm = Call POST /auth/register @{ username = "adm$(Get-Random -Maximum 9999)"; password = $pw; email = "e$(Get-Random)@t.test"; invite = $ai3.code }
Call PUT "/admin/users/$($adm.user.username)/role" @{ role = "admin" } $a.token | Out-Null
Expect-Fail 403 { Call GET /admin/overview $null $out.token }
$ov = Call GET /admin/overview $null $adm.token
if ($ov.users -lt 3 -or $ov.guilds -lt 1 -or $ov.channels -lt 2) { throw "overview com contagens erradas: $($ov | ConvertTo-Json -Compress)" }
$ags = Call GET /admin/guilds $null $adm.token
$mine = @($ags) | Where-Object { $_.id -eq $g.id }
if (-not $mine -or $mine.members -lt 2 -or -not $mine.owner_name) { throw "admin/guilds nao lista o servidor com membros e dono" }
$tmp = Call POST /guilds @{ name = "Temp" } $a.token
Expect-Fail 403 { Call DELETE "/admin/guilds/$($tmp.id)" $null $adm.token }
Call DELETE "/admin/guilds/$($tmp.id)" $null $a.token | Out-Null
if (@(Call GET /admin/guilds $null $a.token | Where-Object { $_.id -eq $tmp.id }).Count -ne 0) { throw "servidor apagado ainda listado" }
Expect-Fail 404 { Call DELETE "/admin/guilds/$($tmp.id)" $null $a.token }
$inv = Call POST /admin/invites @{ uses = 3 } $adm.token
$ainv = Call GET /admin/invites $null $adm.token
$found = @($ainv) | Where-Object { $_.code -eq $inv.code }
if (-not $found -or $found.uses_left -ne 3) { throw "convite ativo nao listado" }
Expect-Fail 403 { Call GET /admin/invites $null $out.token }
Call DELETE "/admin/invites/$($inv.code)" $null $adm.token | Out-Null
Expect-Fail 404 { Call DELETE "/admin/invites/$($inv.code)" $null $adm.token }
Expect-Fail 404 { Call DELETE "/admin/invites/naoexiste" $null $adm.token }
$acts2 = @(Call GET "/admin/logs?limit=200" $null $a.token | ForEach-Object { $_.action })
foreach ($need in "guild_delete","invite_revoke") { if ($acts2 -notcontains $need) { throw "audit_log sem $need" } }
"admin: overview, servidores (apagar so dono), convites (listar/revogar), auditoria"

# --- convite por URL (Marco 3) ---
$pi = Call POST "/guilds/$($g.id)/invites" @{ uses = 2 } $a.token
$pv = Call GET "/invites/$($pi.code)/preview"
if ($pv.guild_name -ne "Amigos" -or $pv.members -lt 2) { throw "preview errado: $($pv | ConvertTo-Json -Compress)" }
Expect-Fail 404 { Call GET "/invites/naoexiste/preview" }
$ai4 = Call POST /admin/invites @{ uses = 2 } $a.token
$apv = Call GET "/invites/$($ai4.code)/preview"                # convite de conta: link tambem
if ($apv.kind -ne "account" -or $apv.guild_name -ne "") { throw "preview do convite de conta errado" }
if ((Invoke-WebRequest -UseBasicParsing "$Base/invite/$($ai4.code)").Content -notmatch "Criar minha conta") { throw "pagina do convite de conta" }
if ($pv.kind -ne "guild") { throw "kind do convite de servidor" }
$html = (Invoke-WebRequest -UseBasicParsing "$Base/invite/$($pi.code)").Content
if ($html -notmatch "Amigos" -or $html -notmatch "novinho://invite/$($pi.code)") { throw "pagina do convite sem nome/botao" }
Expect-Fail 404 { Invoke-WebRequest -UseBasicParsing "$Base/invite/naoexiste" }
if ((Invoke-WebRequest -UseBasicParsing "$Base/download").StatusCode -ne 200) { throw "/download" }
$xg = Call POST /guilds @{ name = "<b>x</b>" } $a.token
$xi = Call POST "/guilds/$($xg.id)/invites" @{ uses = 1 } $a.token
$xh = (Invoke-WebRequest -UseBasicParsing "$Base/invite/$($xi.code)").Content
if ($xh -match "<b>x</b>" -or $xh -notmatch "&lt;b&gt;") { throw "nome do servidor nao foi escapado na pagina" }
# expirado: preview 404 e join 400
docker exec novinho-test-pg psql -U postgres -d novinho -c "UPDATE invites SET expires_at = 1 WHERE code = '$($pi.code)'" | Out-Null
Expect-Fail 404 { Call GET "/invites/$($pi.code)/preview" }
Expect-Fail 400 { Call POST "/invites/$($pi.code)/join" $null $adm.token }
# sair do servidor: membro sai, dono nao
$li = Call POST "/guilds/$($g.id)/invites" @{ uses = 1 } $a.token
Call POST "/invites/$($li.code)/join" $null $adm.token | Out-Null
Call DELETE "/guilds/$($g.id)/members/me" $null $adm.token | Out-Null
if (@(Call GET /guilds $null $adm.token | Where-Object { $_.id -eq $g.id }).Count -ne 0) { throw "saiu mas o servidor continua na lista" }
Expect-Fail 404 { Call DELETE "/guilds/$($g.id)/members/me" $null $adm.token }
Expect-Fail 409 { Call DELETE "/guilds/$($g.id)/members/me" $null $a.token }
"convite por URL: preview publico, pagina web (escapada), expiracao, sair do servidor"

# --- e-mail: cadastro, convite unico, SMTP (Mailpit), esqueci a senha, edicao pelo admin ---
$mail = "http://127.0.0.1:8025/api/v1"
$hasMail = $false; try { Invoke-RestMethod "$mail/info" | Out-Null; $hasMail = $true } catch {}
if ($hasMail) { Invoke-RestMethod -Method Delete "$mail/messages" | Out-Null }
$cfg = Call GET /auth/config
$ui = Call POST /admin/invites @{ uses = 3 } $a.token
Expect-Fail 400 { Call POST /auth/register @{ username = "sememail$(Get-Random -Maximum 999)"; password = $pw; email = ""; invite = $ui.code } }
Expect-Fail 400 { Call POST /auth/register @{ username = "emailruim$(Get-Random -Maximum 999)"; password = $pw; email = "nao-e-email"; invite = $ui.code } }
$em1 = "Multi$(Get-Random -Maximum 9999)@T.test"
$m1 = Call POST /auth/register @{ username = "multi$(Get-Random -Maximum 9999)"; password = $pw; email = $em1; invite = $ui.code }
Expect-Fail 409 { Call POST /auth/register @{ username = "outro$(Get-Random -Maximum 9999)"; password = $pw; email = $em1.ToLower(); invite = $ui.code } }
$m2 = Call POST /auth/register @{ username = "multi$(Get-Random -Maximum 9999)"; password = $pw; email = "m2$(Get-Random)@t.test"; invite = $ui.code }
(Call GET /me/email $null $m1.token).email | ForEach-Object { if ($_ -ne $em1.ToLower()) { throw "email guardado errado: $_" } }
# convite unico: preso ao e-mail, expira, 1 uso
$target = "unico$(Get-Random -Maximum 9999)@t.test"
$si = Call POST /admin/invites @{ email = $target; days = 15 } $a.token
$sp = Call GET "/invites/$($si.code)/preview"
if ($sp.email -ne $target -or $sp.kind -ne "account") { throw "preview do convite unico errado" }
$inv = (Call GET /admin/invites $null $a.token) | Where-Object code -eq $si.code
$days = [math]::Round(($inv.expires_at - $inv.created_at) / 86400000)
if ($days -ne 15) { throw "validade deveria ser 15 dias, veio $days" }
Expect-Fail 400 { Call POST /auth/register @{ username = "troca$(Get-Random -Maximum 999)"; password = $pw; email = "outro@t.test"; invite = $si.code } }
Expect-Fail 409 { Call POST /admin/invites @{ email = $em1 } $a.token }
$un = Call POST /auth/register @{ username = "unico$(Get-Random -Maximum 9999)"; password = $pw; email = $target.ToUpper(); invite = $si.code }
Expect-Fail 400 { Call POST /auth/register @{ username = "reuso$(Get-Random -Maximum 999)"; password = $pw; email = $target; invite = $si.code } }
# convite unico expirado
$ex = Call POST /admin/invites @{ email = "exp$(Get-Random)@t.test"; days = 1 } $a.token
docker exec novinho-test-pg psql -U postgres -d novinho -c "UPDATE invites SET expires_at = 1 WHERE code = '$($ex.code)'" | Out-Null
Expect-Fail 404 { Call GET "/invites/$($ex.code)/preview" }
# membro nao cria convite; so o painel muda nome/e-mail
Expect-Fail 403 { Call POST /admin/invites @{ email = "x@t.test" } $m1.token }
Expect-Fail 403 { Call PATCH "/admin/users/$($m2.user.username)" @{ email = "x@t.test" } $m1.token }
$chg = Call PATCH "/admin/users/$($m2.user.username)" @{ username = "renomeado$(Get-Random -Maximum 9999)"; email = "novo$(Get-Random)@t.test" } $a.token
if ($chg.user.display_name -ne $chg.user.username) { throw "display_name deveria acompanhar o usuario" }
Expect-Fail 409 { Call PATCH "/admin/users/$($chg.user.username)" @{ email = $em1 } $a.token }
Expect-Fail 409 { Call PATCH "/admin/users/$($chg.user.username)" @{ username = $m1.user.username } $a.token }
if (@(Call GET /admin/users $null $a.token | Where-Object { $_.user.username -eq $chg.user.username -and $_.email }).Count -ne 1) { throw "lista admin sem e-mail" }
if ($cfg.smtp -and $hasMail) {
    Call POST /auth/forgot @{ email = "naoexiste@t.test" } | Out-Null
    $before = (Invoke-RestMethod "$mail/messages").total
    if ($before -ne 0) { throw "forgot de e-mail inexistente nao deveria enviar nada" }
    # convite unico enviado por e-mail
    $se = Call POST /admin/invites @{ email = "enviado$(Get-Random)@t.test"; days = 7; send = $true } $a.token
    if (-not $se.emailed) { throw "convite nao foi enviado" }
    Start-Sleep 1
    $msgs = (Invoke-RestMethod "$mail/messages").messages
    if (-not ($msgs | Where-Object { $_.Subject -like "Convite*" })) { throw "convite nao chegou na caixa" }
    Expect-Fail 400 { Call POST /admin/invites @{ send = $true } $a.token }
    # esqueci a senha
    Call POST /auth/forgot @{ email = $em1 } | Out-Null
    Start-Sleep 2
    $rm = (Invoke-RestMethod "$mail/messages").messages | Where-Object { $_.Subject -like "Redefinir*" } | Select-Object -First 1
    if (-not $rm) { throw "e-mail de redefinicao nao chegou" }
    $txt = (Invoke-RestMethod "$mail/message/$($rm.ID)").Text
    if ($txt -notmatch "/reset/([0-9a-f]{64})") { throw "link de redefinicao ausente" }
    $tok = $Matches[1]
    $rp = Invoke-WebRequest "$Base/reset/$tok" -UseBasicParsing
    if ($rp.Content -notmatch "Nova senha") { throw "pagina de redefinicao" }
    Expect-Fail 400 { Call POST /auth/reset @{ token = $tok; password = "curta" } }
    Call POST /auth/reset @{ token = $tok; password = "nova-senha-999" } | Out-Null
    Expect-Fail 400 { Call POST /auth/reset @{ token = $tok; password = "outra-senha-999" } }
    Expect-Fail 401 { Call GET /me $null $m1.token }
    Call POST /auth/login @{ username = $m1.user.username; password = "nova-senha-999" } | Out-Null
    Expect-Fail 400 { Call POST /auth/reset @{ token = "0" * 64; password = "nova-senha-999" } }
    "SMTP: convite enviado, esqueci a senha (token unico, derruba sessoes), pagina /reset"
}
"e-mail obrigatorio e unico, convite universal N usos, convite unico (e-mail fixo, expira), edicao pelo admin"

# --- tempo real + histórico ---
$text = (Call GET "/guilds/$($g.id)/channels" $null $a.token) | Where-Object name -eq geral
$ws = [System.Net.WebSockets.ClientWebSocket]::new()
$ws.ConnectAsync([Uri]("ws" + $Base.Substring(4) + "/gateway?token=$($b.token)"), [Threading.CancellationToken]::None).Wait()
$buf = New-Object byte[] 65536
$null = $ws.ReceiveAsync($buf, [Threading.CancellationToken]::None).Result
Call POST "/channels/$($text.id)/messages" @{ content = "oi bia" } $a.token | Out-Null
$txt = ""
for ($k = 0; $k -lt 5 -and $txt -notmatch "MessageCreate"; $k++) {   # pode vir PresenceUpdate antes
    $task = $ws.ReceiveAsync($buf, [Threading.CancellationToken]::None)
    if (-not $task.Wait(5000)) { throw "WS não recebeu MessageCreate" }
    $txt = [Text.Encoding]::UTF8.GetString($buf, 0, $task.Result.Count)
}
if ($txt -notmatch "MessageCreate" -or $txt -notmatch "oi bia") { throw "evento inesperado" }
"ws recebeu MessageCreate em tempo real"
$hist = Call GET "/channels/$($text.id)/messages" $null $b.token
"histórico: $($hist.Count) msg"
"OK"


