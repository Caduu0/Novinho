# Testa cargos personalizados, permissões, desativar conta e editar/excluir canal.
# Precisa do servidor com os dados do seed-dev.ps1 (eduardo=dono, bia=admin, carlos/dani=membros).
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
$dan = (Call POST /auth/login @{ username = "dani"; password = $pw }).token

# --- permissões base ---
$mp = Call GET /me/permissions $null $ed
if ($mp.perms.Count -ne 14) { throw "dono deveria ter 14 permissões" }
$bp = Call GET /me/permissions $null $bia
if ($bp.perms -contains "manage_roles" -or $bp.perms.Count -ne 13) { throw "admin: todas menos manage_roles" }
if ((Call GET /me/permissions $null $car).perms.Count -ne 0) { throw "membro começa sem permissões" }
"permissões base ok"

# --- só quem tem manage_roles cria cargo; ninguém concede o que não tem ---
Expect-Fail 403 { Call POST /admin/roles @{ name = "X"; perms = @("view_logs") } $bia }
Expect-Fail 403 { Call POST /admin/roles @{ name = "X"; perms = @("view_logs") } $car }
Expect-Fail 400 { Call POST /admin/roles @{ name = "X"; perms = @("inventada") } $ed }
Expect-Fail 400 { Call POST /admin/roles @{ name = "X"; color = "vermelho"; perms = @() } $ed }
$amigo = Call POST /admin/roles @{ name = "Amigo"; color = "#10b981"; perms = @("admin_panel", "create_invites") } $ed
Expect-Fail 409 { Call POST /admin/roles @{ name = "amigo"; perms = @() } $ed }
if ((Call GET /admin/roles $null $ed).Count -ne 4) { throw "lista de cargos (3 base + Amigo)" }
"cargo Amigo criado (e duplicado/validações barrados)"

# --- cargos base: editar nome/cor/permissões; dono não é excluível ---
$bases = Call GET /admin/roles $null $ed
$adm = $bases | Where-Object { $_.base -eq "admin" }
$mem = $bases | Where-Object { $_.base -eq "member" }
$own = $bases | Where-Object { $_.base -eq "owner" }
Expect-Fail 403 { Call PATCH "/admin/roles/$($adm.id)" @{ name = "X"; color = "#112233"; perms = @() } $bia }
Expect-Fail 400 { Call DELETE "/admin/roles/$($own.id)" $null $ed }
Expect-Fail 400 { Call DELETE "/admin/roles/$($mem.id)" $null $ed }
Call PATCH "/admin/roles/$($own.id)" @{ name = "Chefe"; color = "#ffaa00"; perms = @() } $ed | Out-Null
if ((Call GET /me/permissions $null $ed).perms.Count -ne 14) { throw "dono mantém todas as permissões" }
Call PATCH "/admin/roles/$($own.id)" @{ name = "Dono"; color = "#f0b232"; perms = @() } $ed | Out-Null
Call PATCH "/admin/roles/$($mem.id)" @{ name = "Membro"; color = "#94a3b8"; perms = @("create_invites") } $ed | Out-Null
if ((Call GET /me/permissions $null $dan).perms -notcontains "create_invites") { throw "membro deveria poder convidar" }
Call PATCH "/admin/roles/$($mem.id)" @{ name = "Membro"; color = "#94a3b8"; perms = @() } $ed | Out-Null
if ((Call GET /me/permissions $null $dan).perms.Count -ne 0) { throw "membro volta sem permissões" }
Call PATCH "/admin/roles/$($adm.id)" @{ name = "Moderador"; color = "#112233"; perms = @("view_logs") } $ed | Out-Null
if ((Call GET /me/permissions $null $bia).perms.Count -ne 1) { throw "admin editado: só view_logs" }
Call PATCH "/admin/roles/$($adm.id)" @{ name = "Admin"; color = "#8b5cf6"; perms = @("admin_panel","manage_server","manage_channels","create_invites","revoke_invites","edit_users","disable_users","delete_users","view_logs","move_members") } $ed | Out-Null
"cargos base: editáveis (dono sempre completo); Dono e Membro não excluem"

# --- carlos ainda sem cargo: nada de admin ---
Expect-Fail 403 { Call GET /admin/overview $null $car }
Expect-Fail 403 { Call GET /admin/roles $null $car }
Expect-Fail 403 { Call POST /admin/invites @{ uses = 1 } $car }

# --- atribui Amigo ao carlos: só algumas permissões ---
Expect-Fail 403 { Call PUT "/admin/users/carlos/roles/$($amigo.id)" $null $bia }     # admin sem manage_roles
$cu = Call PUT "/admin/users/carlos/roles/$($amigo.id)" $null $ed
if ($cu.roles -notcontains $amigo.id) { throw "carlos deveria ter o cargo" }
$cp = (Call GET /me/permissions $null $car).perms
if (($cp -join ",") -ne "admin_panel,create_invites") { throw "perms do carlos: $($cp -join ',')" }
Call GET /admin/overview $null $car | Out-Null                    # tem admin_panel
Call GET /admin/users $null $car | Out-Null
$inv = Call POST /admin/invites @{ uses = 1 } $car                # tem create_invites
Expect-Fail 403 { Call DELETE "/admin/invites/$($inv.code)" $null $car }              # não tem revoke_invites
Expect-Fail 403 { Call GET /admin/logs $null $car }                                  # não tem view_logs
Expect-Fail 403 { Call PATCH /admin/users/dani @{ email = "x@t.test" } $car }       # não tem edit_users
Expect-Fail 403 { Call DELETE /admin/users/dani $null $car }                         # não tem delete_users
Expect-Fail 403 { Call PUT /admin/users/dani/disabled @{ disabled = $true } $car }
Expect-Fail 403 { Call PATCH /guilds/1 @{ name = "x" } $car }
$g = (Call GET /guilds $null $ed)[0]
Expect-Fail 403 { Call POST "/guilds/$($g.id)/categories" @{ name = "hack" } $car }
"carlos (Amigo) só faz o que o cargo permite; o resto dá 403 no servidor"

# --- editar cargo: permissões passam a valer na hora ---
Call PATCH "/admin/roles/$($amigo.id)" @{ name = "Amigo"; color = "#10b981"; perms = @("admin_panel", "create_invites", "revoke_invites", "manage_channels") } $ed | Out-Null
Call DELETE "/admin/invites/$($inv.code)" $null $car | Out-Null
$chs = Call GET "/guilds/$($g.id)/channels" $null $car
$mc = Call POST "/guilds/$($g.id)/channels" @{ name = "teste-cargo"; kind = "text" } $car
$ren = Call PATCH "/channels/$($mc.id)" @{ name = "renomeado" } $car
if ($ren.name -ne "renomeado") { throw "renomear canal" }
Expect-Fail 400 { Call PATCH "/channels/$($mc.id)" @{ name = "  " } $car }
Call POST "/channels/$($mc.id)/messages" @{ content = "vai sumir" } $car | Out-Null
Call DELETE "/channels/$($mc.id)" $null $car | Out-Null
Expect-Fail 404 { Call DELETE "/channels/$($mc.id)" $null $car }
Expect-Fail 403 { Call DELETE "/channels/$($chs[0].id)" $null $dan }                # dani é membro puro
"editar cargo vale na hora; canal criado/renomeado/excluído por quem tem manage_channels"

# --- anti-escalada: carlos não mexe em quem tem mais poder; admin não mexe em admin/dono ---
Expect-Fail 403 { Call PATCH /admin/users/bia @{ email = "novo@t.test" } $bia | Out-Null; Call PATCH /admin/users/eduardo @{ email = "n@t.test" } $bia }
Expect-Fail 403 { Call PUT /admin/users/eduardo/disabled @{ disabled = $true } $bia }
Expect-Fail 400 { Call PUT /admin/users/eduardo/disabled @{ disabled = $true } $ed }  # nem a si mesmo
"hierarquia: admin não desativa dono; dono não se desativa"

# --- desativar conta ---
$du = Call PUT /admin/users/dani/disabled @{ disabled = $true } $bia
if (-not $du.disabled) { throw "dani deveria estar desativada" }
Expect-Fail 401 { Call GET /me $null $dan }                                           # sessão caiu
Expect-Fail 409 { Call POST /auth/login @{ username = "dani"; password = $pw } }     # não entra
$list = Call GET /admin/users $null $ed
if (-not ($list | Where-Object { $_.user.username -eq "dani" }).disabled) { throw "lista deveria marcar desativada" }
Call PUT /admin/users/dani/disabled @{ disabled = $false } $bia | Out-Null
Call POST /auth/login @{ username = "dani"; password = $pw } | Out-Null
"desativar: derruba sessão, bloqueia login, reativar volta"

# --- remover cargo e excluir cargo ---
Call DELETE "/admin/users/carlos/roles/$($amigo.id)" $null $ed | Out-Null
if ((Call GET /me/permissions $null $car).perms.Count -ne 0) { throw "carlos deveria ficar sem permissões" }
Call PUT "/admin/users/carlos/roles/$($amigo.id)" $null $ed | Out-Null
Call DELETE "/admin/roles/$($amigo.id)" $null $ed | Out-Null
if ((Call GET /me/permissions $null $car).perms.Count -ne 0) { throw "excluir cargo deveria tirar as permissões" }
foreach ($need in "role_create", "role_assign", "user_disable", "channel_delete") {
    if (-not (Call GET "/admin/logs?action=$need" $null $ed).Count) { throw "auditoria sem $need" }
}
"remover/excluir cargo tira as permissões; auditoria registrou"
"TUDO OK"


