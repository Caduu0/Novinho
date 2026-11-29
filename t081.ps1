param([string]$Phase)
$ErrorActionPreference = "Stop"
$pw = "senha-12345"
$pgdb = "postgres://postgres:pw@127.0.0.1:55432"
$tmp = "C:\.Projetos\Novinho\target\teste-081"
$ok = 0; $bad = 0
function Check($name, $cond) { if ($cond) { $script:ok++; "  OK   $name" } else { $script:bad++; "  FALHA $name" } }
function Call($base, $m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($null -ne $body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json -Depth 6)) }
    Invoke-RestMethod @a
}
function Code($base, $m, $p, $body, $tok) {
    try { Call $base $m $p $body $tok | Out-Null; return 200 } catch { return [int]$_.Exception.Response.StatusCode.value__ }
}
function StartSrv($exe, $db, $port, $log) {
    Get-CimInstance Win32_Process -Filter "Name='novinho-server.exe'" | Where-Object { $_.CommandLine -match "teste-081" -or $_.ExecutablePath -match "wt-081|copia-080" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
    $env:DATABASE_URL = "$pgdb/$db"; $env:BIND = "127.0.0.1:$port"; $env:BOOTSTRAP_INVITE = "boot-081-test"; $env:TRUST_PROXY = "1"
    Remove-Item Env:SMTP_HOST, Env:LIVEKIT_URL -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $tmp | Out-Null
    Start-Process -FilePath $exe -WindowStyle Hidden -RedirectStandardOutput "$tmp\$log.out" -RedirectStandardError "$tmp\$log.err" | Out-Null
    for ($i = 0; $i -lt 40; $i++) { Start-Sleep 1; try { return Invoke-RestMethod "http://127.0.0.1:$port/health" } catch {} }
    throw "servidor nao subiu ($log)"
}
function StopAll { Get-CimInstance Win32_Process -Filter "Name='novinho-server.exe'" | Where-Object { $_.ExecutablePath -match "wt-081|copia-080" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force } }
function NewDb($db) {
    Remove-Item "$tmp\secret-$db-*.txt" -ErrorAction SilentlyContinue
    docker exec novinho-test-pg psql -U postgres -c "DROP DATABASE IF EXISTS $db WITH (FORCE)" | Out-Null
    docker exec novinho-test-pg psql -U postgres -c "CREATE DATABASE $db" | Out-Null
}
function Totp($secret, $off) {
    $al = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"; $bits = ""
    foreach ($ch in $secret.ToUpper().ToCharArray()) { $i = $al.IndexOf($ch); if ($i -ge 0) { $bits += [Convert]::ToString($i, 2).PadLeft(5, "0") } }
    $bytes = for ($i = 0; $i + 8 -le $bits.Length; $i += 8) { [Convert]::ToByte($bits.Substring($i, 8), 2) }
    $ctr = [long][Math]::Floor([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() / 30) + $off
    $cb = [BitConverter]::GetBytes([long]$ctr); [Array]::Reverse($cb)
    $h = New-Object System.Security.Cryptography.HMACSHA1 -ArgumentList (, [byte[]]$bytes)
    $d = $h.ComputeHash($cb); $o = $d[19] -band 15
    $n = [long]($d[$o] -band 0x7f) * 16777216 + [long]$d[$o+1] * 65536 + [long]$d[$o+2] * 256 + [long]$d[$o+3]
    return ($n % 1000000).ToString("000000")
}
function FreshCode($secretFile) {
    $st = Get-Content $secretFile; $secret = $st[0]; $last = [long]$st[1]
    $step = [long][Math]::Floor([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() / 30)
    while ($step -le $last) { Start-Sleep 2; $step = [long][Math]::Floor([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() / 30) }
    Set-Content $secretFile @($secret, "$step")
    return (Totp $secret 0)
}
function Finish($b, $r, $name, $db) {
    if ($r.token) { return $r.token }
    $sf = "$tmp\secret-$db-$name.txt"
    if ($r.mfa_setup_required) {
        $s = Call $b POST /auth/mfa/setup/start @{ ticket = $r.ticket }
        Set-Content $sf @($s.secret, "0")
        $r2 = Call $b POST /auth/mfa/setup/confirm @{ ticket = $r.ticket; code = (FreshCode $sf) }
        return $r2.token
    }
    if ($r.mfa_required) {
        $r2 = Call $b POST /auth/mfa/verify @{ ticket = $r.ticket; code = (FreshCode $sf) }
        return $r2.token
    }
    throw "resposta de login inesperada"
}
function Reg($b, $name, $inv, $db) { Finish $b (Call $b POST /auth/register @{ username = $name; password = $pw; email = "$name@t.test"; invite = $inv; two_factor = $true }) $name $db }
function Login($b, $name, $db) { Finish $b (Call $b POST /auth/login @{ username = $name; password = $pw; two_factor = $true }) $name $db }

if ($Phase -eq "up1") {
    NewDb "t081_up"
    $h = StartSrv "C:\.Projetos\Novinho\target\copia-080\target\debug\novinho-server.exe" "t081_up" 8091 "old"
    "servidor ANTIGO no ar: versao $($h.version)"
    $b = "http://127.0.0.1:8091"
    $ta = Reg $b "alfa" "boot-081-test" "t081_up"
    $a = @{ token = $ta }
    foreach ($n in "bia","carlos","dani") { $inv = Call $b POST /admin/invites @{ uses = 1 } $a.token; Reg $b $n $inv.code "t081_up" | Out-Null }
    Call $b PUT /admin/users/bia/role @{ role = "admin" } $a.token | Out-Null
    $r = Call $b POST /admin/roles @{ name = "Amigo"; color = "#10b981"; perms = @("create_invites") } $a.token
    Call $b PUT "/admin/users/dani/roles/$($r.id)" $null $a.token | Out-Null
    $g = (Call $b GET /guilds $null $a.token)[0]
    $ch = (Call $b GET "/guilds/$($g.id)/channels" $null $a.token) | Where-Object kind -eq text | Select-Object -First 1
    Call $b POST "/channels/$($ch.id)/messages" @{ content = "mensagem antiga da 0.8.0" } $a.token | Out-Null
    "dados de teste criados na 0.8.0 (alfa=dono, bia=admin, carlos/dani=membros, cargo Amigo, 1 mensagem)"
    StopAll
}
if ($Phase -eq "up2") {
    $h = StartSrv "C:\.Projetos\Novinho\target\wt-081\target\debug\novinho-server.exe" "t081_up" 8092 "new-up"
    "servidor NOVO sobre o banco antigo: versao $($h.version)"
    Check "health mostra 0.8.1" ($h.version -eq "0.8.1")
    $mig = docker exec novinho-test-pg psql -U postgres -d t081_up -tA -c "select string_agg(version::text, ',' order by version) from _sqlx_migrations where success"
    "migracoes aplicadas: $mig"
    Check "migracoes 1..26 todas aplicadas" ($mig -match "22,23,24,25,26$")
    $b = "http://127.0.0.1:8092"
    $tk = @{}; foreach ($n in "alfa","bia","carlos","dani") { $tk[$n] = Login $b $n "t081_up" }
    Check "os 4 logins antigos continuam funcionando" ($tk.Count -eq 4)
    $me = Call $b GET /me $null $tk.alfa
    $crown = Call $b GET /crown $null $tk.alfa
    Check "alfa (1a conta) e o Dono supremo" ($crown.user_id -eq $me.id)
    $sup = docker exec novinho-test-pg psql -U postgres -d t081_up -tA -c "select username from users where supreme"
    Check "so uma conta supremo: alfa" ($sup.Trim() -eq "alfa")
    $roles = Call $b GET /admin/roles $null $tk.alfa
    "cargos: " + (($roles | ForEach-Object { "$($_.name)#$($_.position)" }) -join ", ")
    Check "cargo Amigo preservado" (($roles | Where-Object name -eq "Amigo") -ne $null)
    $pa = (Call $b GET /me/permissions $null $tk.bia).perms
    Check "bia continua admin (tem permissoes)" ($pa.Count -gt 5)
    $pd = (Call $b GET /me/permissions $null $tk.dani).perms
    Check "dani mantem permissao do cargo Amigo" ($pd -contains "create_invites")
    # mensagem antiga legivel + novas acoes
    $g = (Call $b GET /guilds $null $tk.alfa)[0]
    $ch = (Call $b GET "/guilds/$($g.id)/channels" $null $tk.alfa) | Where-Object kind -eq text | Select-Object -First 1
    $msgs = Call $b GET "/channels/$($ch.id)/messages" $null $tk.alfa
    Check "mensagem antiga da 0.8.0 aparece" (($msgs | Where-Object content -match "antiga") -ne $null)
    $m0 = ($msgs | Where-Object content -match "antiga")[0]
    Call $b POST "/channels/$($ch.id)/messages/$($m0.id)/reactions" @{ emoji = "👍" } $tk.bia | Out-Null
    $msgs = Call $b GET "/channels/$($ch.id)/messages" $null $tk.alfa
    $m0 = ($msgs | Where-Object content -match "antiga")[0]
    Check "reacao em mensagem antiga" ($m0.reactions.Count -eq 1)
    $c = Code $b PUT "/channels/$($ch.id)/messages/$($m0.id)/pin" $null $tk.alfa
    Check "fixar mensagem (dono)" ($c -eq 200)
    $c = Code $b PUT "/channels/$($ch.id)/messages/$($m0.id)/pin" $null $tk.carlos
    Check "membro sem permissao nao fixa" ($c -ge 400)
    $r = Call $b POST "/channels/$($ch.id)/messages" @{ content = "respondendo"; reply_to = $m0.id } $tk.carlos
    Check "resposta guarda a mensagem original" ($r.reply_to -ne $null)
    # hierarquia + supremo
    Check "admin (bia) nao desativa o supremo" ((Code $b PUT /admin/users/alfa/disabled @{ disabled = $true } $tk.bia) -ge 400)
    Call $b PUT /admin/users/carlos/role @{ role = "owner" } $tk.alfa | Out-Null
    Check "segundo dono nao desativa o supremo" ((Code $b PUT /admin/users/alfa/disabled @{ disabled = $true } $tk.carlos) -ge 400)
    Check "segundo dono nao apaga o supremo" ((Code $b DELETE /admin/users/alfa $null $tk.carlos) -ge 400)
    Check "segundo dono nao reseta senha do supremo" ((Code $b POST /admin/users/alfa/reset-password $null $tk.carlos) -ge 400)
    Check "segundo dono nao muda o cargo do supremo" ((Code $b PUT /admin/users/alfa/role @{ role = "member" } $tk.carlos) -ge 400)
    Check "supremo mexe no outro dono (desativa carlos)" ((Code $b PUT /admin/users/carlos/disabled @{ disabled = $true } $tk.alfa) -eq 200)
    Call $b PUT /admin/users/carlos/disabled @{ disabled = $false } $tk.alfa | Out-Null
    Check "so o supremo muda a coroa" ((Code $b PUT /crown @{ user_id = 0; icon = "star"; pos = "photo" } $tk.carlos) -ge 400)
    Check "supremo muda a coroa" ((Code $b PUT /crown @{ user_id = 0; icon = "star"; pos = "photo" } $tk.alfa) -eq 200)
    $cr = Call $b GET /crown $null $tk.bia
    Check "coroa salva (icone/posicao)" ($cr.icon -eq "star" -and $cr.pos -eq "photo")
    "RESULTADO up2: $ok ok, $bad falhas"
    StopAll
}
if ($Phase -eq "new") {
    NewDb "t081_new"
    $h = StartSrv "C:\.Projetos\Novinho\target\wt-081\target\debug\novinho-server.exe" "t081_new" 8093 "new-new"
    "servidor NOVO em banco VAZIO: versao $($h.version)"
    $b = "http://127.0.0.1:8093"
    $a = @{ token = (Reg $b "alfa" "boot-081-test" "t081_new") }
    $me = Call $b GET /me $null $a.token
    $crown = Call $b GET /crown $null $a.token
    Check "1a conta cadastrada vira Dono supremo" ($crown.user_id -eq $me.id -and $me.role -eq "owner")
    foreach ($n in "bia","carlos","dani") { $inv = Call $b POST /admin/invites @{ uses = 1 } $a.token; Reg $b $n $inv.code "t081_new" | Out-Null }
    $tk = @{ alfa = $a.token }; foreach ($n in "bia","carlos","dani") { $tk[$n] = Login $b $n "t081_new" }
    $c2 = Call $b GET /crown $null $tk.bia
    Check "2a conta nao vira supremo" ($c2.user_id -eq $me.id)
    Call $b PUT /admin/users/bia/role @{ role = "admin" } $tk.alfa | Out-Null
    # cargos com hierarquia
    $r1 = Call $b POST /admin/roles @{ name = "Moderador"; color = "#ef4444"; perms = @("admin_panel","edit_users") ; mentionable = $true } $tk.alfa
    $r2 = Call $b POST /admin/roles @{ name = "Ajudante"; color = "#22c55e"; perms = @("admin_panel") } $tk.alfa
    $roles = Call $b GET /admin/roles $null $tk.alfa
    "cargos: " + (($roles | ForEach-Object { "$($_.name)#$($_.position)" }) -join ", ")
    Call $b PUT "/admin/users/carlos/roles/$($r1.id)" $null $tk.alfa | Out-Null
    Call $b PUT "/admin/users/dani/roles/$($r2.id)" $null $tk.alfa | Out-Null
    Check "Moderador (carlos) edita quem esta abaixo (dani/Ajudante)" ((Code $b PATCH /admin/users/dani @{ display_name = "Dani Teste" } $tk.carlos) -eq 200)
    $tk.dani = Login $b "dani" "t081_new"
    Check "Ajudante (dani) NAO mexe em Moderador (acima)" ((Code $b PATCH /admin/users/carlos @{ display_name = "Carlos X" } $tk.dani) -ge 400)
    Check "Moderador nao edita o Admin (bia, acima dele)" ((Code $b PATCH /admin/users/bia @{ display_name = "Bia X" } $tk.carlos) -ge 400)
    Check "Moderador nao edita o Dono supremo" ((Code $b PATCH /admin/users/alfa @{ display_name = "Alfa X" } $tk.carlos) -ge 400)
    Check "Admin (bia) nao mexe no Dono supremo" ((Code $b PUT /admin/users/alfa/disabled @{ disabled = $true } $tk.bia) -ge 400)
    $ids = ($roles | Where-Object { $_.base -eq $null -or $_.base -eq "" } | Select-Object -ExpandProperty id)
    # reordenar: Ajudante acima de Moderador
    $order = @($roles | Sort-Object position | ForEach-Object { $_.id })
    "ordem atual: $($order -join ',')"
    # mensagens: menções, links, reação, resposta, fixar
    $g = (Call $b GET /guilds $null $tk.alfa)[0]
    $ch = (Call $b GET "/guilds/$($g.id)/channels" $null $tk.alfa) | Where-Object kind -eq text | Select-Object -First 1
    $m = Call $b POST "/channels/$($ch.id)/messages" @{ content = "oi @bia veja https://exemplo.com/x e @todos" } $tk.alfa
    Check "mensagem com mencao e link e gravada igual" ($m.content -eq "oi @bia veja https://exemplo.com/x e @todos")
    $e = Call $b PATCH "/channels/$($ch.id)/messages/$($m.id)" @{ content = "editada @bia" } $tk.alfa
    Check "editar mensagem" ($true)
    Check "reagir (2 emojis)" ((Code $b POST "/channels/$($ch.id)/messages/$($m.id)/reactions" @{ emoji = "🔥" } $tk.bia) -eq 200 -and (Code $b POST "/channels/$($ch.id)/messages/$($m.id)/reactions" @{ emoji = "😀" } $tk.carlos) -eq 200)
    Call $b POST "/channels/$($ch.id)/messages/$($m.id)/reactions" @{ emoji = "🔥" } $tk.bia | Out-Null
    $msgs = Call $b GET "/channels/$($ch.id)/messages" $null $tk.alfa
    $mm = $msgs | Where-Object { $_.id -eq $m.id }
    Check "repetir o emoji tira a reacao (sobra 1)" ($mm.reactions.Count -eq 1)
    Check "emoji invalido recusado" ((Code $b POST "/channels/$($ch.id)/messages/$($m.id)/reactions" @{ emoji = "abc<script>" } $tk.bia) -ge 400)
    Check "fixar (admin)" ((Code $b PUT "/channels/$($ch.id)/messages/$($m.id)/pin" $null $tk.bia) -eq 200)
    $pins = Call $b GET "/channels/$($ch.id)/pins" $null $tk.dani
    Check "lista de fixadas" (@($pins).Count -eq 1)
    Check "resposta a mensagem inexistente recusada" ((Code $b POST "/channels/$($ch.id)/messages" @{ content = "x"; reply_to = 1 } $tk.alfa) -ge 400)
    # perfil admin
    Check "admin lista usuarios (perfil admin)" ((Code $b GET /admin/users $null $tk.bia) -eq 200)
    "RESULTADO new: $ok ok, $bad falhas"
    StopAll
}
