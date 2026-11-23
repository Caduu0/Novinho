# Testa as funções da v0.5.0 pela API: convite universal com validade e usos, caderno de melhorias (prints, lotes),
# rotas de acesso de canal/categoria, limite de 2 MB da foto/banner e mute imposto por moderador.
# Precisa do servidor com os dados do seed-dev.ps1 (eduardo=dono, bia=admin, carlos/dani=membros).
param([string]$Base = "http://127.0.0.1:8080")
$ErrorActionPreference = "Stop"
function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($null -ne $body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json -Depth 5)) }
    $global:LastCall = "$m $p"
    Invoke-RestMethod @a
}
function Raw($m, $p, [byte[]]$bytes, $tok) {
    $h = @{ Authorization = "Bearer $tok" }
    Invoke-RestMethod -Method $m -Uri "$Base$p" -Headers $h -ContentType "application/octet-stream" -Body $bytes
}
function Status($scriptblock) { try { & $scriptblock | Out-Null; 200 } catch { [int]$_.Exception.Response.StatusCode } }
function Login($u) { (Call POST /auth/login @{ username = $u; password = "senha-12345" }).token }
$ed = Login "eduardo"; $bia = Login "bia"; $car = Login "carlos"; $dan = Login "dani"

# --- convite universal: usos e validade ---
$inv = Call POST /admin/invites @{ uses = 3; days = 2 } $ed
$row = (Call GET /admin/invites $null $ed) | Where-Object code -eq $inv.code
if ($row.max_uses -ne 3 -or $row.uses_left -ne 3) { throw "convite universal: max_uses/uses_left (3/3), veio $($row.max_uses)/$($row.uses_left)" }
$ms = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$delta = ($row.expires_at - $ms) / 86400000.0
if ($delta -lt 1.9 -or $delta -gt 2.1) { throw "convite universal: validade deveria ser ~2 dias, veio $delta" }
Call POST /auth/register @{ username = "novo$(Get-Random -Maximum 9999)"; password = "senha-12345"; email = "n$(Get-Random)@t.test"; invite = $inv.code } | Out-Null
$row = (Call GET /admin/invites $null $ed) | Where-Object code -eq $inv.code
if ($row.uses_left -ne 2 -or $row.max_uses -ne 3) { throw "depois de 1 uso deveria ser 2/3, veio $($row.uses_left)/$($row.max_uses)" }
$forever = Call POST /admin/invites @{ uses = 1 } $ed
if ($null -ne ((Call GET /admin/invites $null $ed) | Where-Object code -eq $forever.code).expires_at) { throw "convite sem dias deveria nunca expirar" }
"convites: universal com validade e usos usados/total"

# --- melhorias (caderno em lotes, com prints) ---
if ((Status { Call GET /admin/improvements $null $car }) -ne 403) { throw "membro não pode ver melhorias" }
$it = Call POST /admin/improvements @{ body = "teste de melhoria"; kind = "bug"; area = "Call" } $ed
if ($it.kind -ne "bug" -or $it.area -ne "Call" -or $it.batch) { throw "pedido criado errado" }
if ((Status { Call POST /admin/improvements @{ body = "x"; kind = "invalido" } $ed }) -ne 400) { throw "tipo inválido deveria dar 400" }
$png = [Convert]::FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
$it = Raw POST "/admin/improvements/$($it.id)/files?name=print.png" $png $ed
if ($it.files.Count -ne 1 -or $it.files[0].mime -ne "image/png") { throw "print não anexado" }
if ((Status { Raw POST "/admin/improvements/$($it.id)/files?name=x.txt" ([Text.Encoding]::UTF8.GetBytes("não é imagem")) $ed }) -ne 400) { throw "arquivo que não é imagem deveria dar 400" }
$bytes = Invoke-WebRequest -UseBasicParsing -Uri "$Base/admin/improvement-files/$($it.files[0].id)" -Headers @{ Authorization = "Bearer $ed" }
if ($bytes.Content.Length -ne $png.Length) { throw "download do print difere" }
$upd = Call PUT "/admin/improvements/$($it.id)" @{ body = "texto novo"; kind = "novo"; area = "" } $ed
if ($upd.body -ne "texto novo" -or $upd.kind -ne "novo" -or $upd.area) { throw "edição do pedido" }
$lst = Call GET /admin/improvements $null $ed
$next = $lst.next_batch
$c = Call POST /admin/improvements/close $null $ed
if ($c.batch -ne $next -or $c.count -lt 1) { throw "fechar lote" }
if ((Status { Call POST /admin/improvements/close $null $ed }) -ne 400) { throw "fechar sem pedidos abertos deveria dar 400" }
$re = Call POST "/admin/improvements/$($it.id)/reopen" $null $ed
if ($re.batch) { throw "reabrir deveria voltar ao lote aberto" }
Call DELETE "/admin/improvements/$($it.id)/files/$($it.files[0].id)" $null $ed | Out-Null
Call DELETE "/admin/improvements/$($it.id)" $null $ed | Out-Null
if (@((Call GET /admin/improvements $null $ed).items | Where-Object id -eq $it.id).Count -ne 0) { throw "pedido não foi excluído" }
"melhorias: criar, tipo, print, baixar, editar, fechar lote, reabrir, excluir, 403 para membro"

# --- acesso de canal/categoria (rotas no plural) ---
$g = (Call GET /guilds $null $ed)[0]
$chs = Call GET "/guilds/$($g.id)/channels" $null $ed
$voz = $chs | Where-Object kind -eq voice | Select-Object -First 1
$cats = Call GET "/guilds/$($g.id)/categories" $null $ed
$cat = $cats[0]
$a1 = Call GET "/channels/$($voz.id)/access" $null $ed
$a2 = Call GET "/categories/$($cat.id)/access" $null $ed
if ($null -eq $a1.subjects -or $null -eq $a2.subjects) { throw "rotas de acesso" }
$carId = ((Call GET "/guilds/$($g.id)/members" $null $ed) | Where-Object { $_.user.username -eq "carlos" }).user.id
Call PUT "/channels/$($voz.id)/access" @{ subjects = @(@{ kind = "user"; id = $carId }) } $ed | Out-Null
$a1 = Call GET "/channels/$($voz.id)/access" $null $ed
if (@($a1.subjects).Count -ne 1 -or $a1.subjects[0].id -ne $carId) { throw "acesso salvo não voltou na consulta" }
Call PUT "/channels/$($voz.id)/access" @{ subjects = @() } $ed | Out-Null
if (@((Call GET "/channels/$($voz.id)/access" $null $ed).subjects).Count -ne 0) { throw "limpar acesso" }
"acesso: rotas /channels/ID/access e /categories/ID/access respondem"

# --- limite de 2 MB na foto/banner ---
$big = New-Object byte[] 2000000; [Array]::Copy([byte[]](0x89,0x50,0x4E,0x47), $big, 4)
Raw PUT /me/avatar $big $dan | Out-Null
$huge = New-Object byte[] 2300000; [Array]::Copy([byte[]](0x89,0x50,0x4E,0x47), $huge, 4)
$st = Status { Raw PUT /me/banner $huge $dan }
if ($st -ne 413 -and $st -ne 400) { throw "banner de 2,3 MB deveria ser recusado, veio $st" }
Call DELETE /me/avatar $null $dan | Out-Null
"imagens: 2 MB aceito, 2,3 MB recusado"

# --- mute imposto por moderador aparece nos voice-states ---
Call PUT /voice/state @{ channel_id = $voz.id } $dan | Out-Null
$vs = (Call GET "/guilds/$($g.id)/voice-states" $null $ed) | Where-Object { $_.user.username -eq "dani" }
if ($vs.forced_mic -or $vs.forced_deaf) { throw "dani não deveria estar mutado" }
Call POST /voice/mute @{ username = "dani"; mic = $true } $ed | Out-Null
$vs = (Call GET "/guilds/$($g.id)/voice-states" $null $ed) | Where-Object { $_.user.username -eq "dani" }
if (-not $vs.forced_mic) { throw "mute do moderador deveria aparecer em forced_mic" }
if ((Status { Call POST /voice/mute @{ username = "dani"; mic = $true } $car }) -ne 403) { throw "membro sem permissão não muta" }
Call POST /voice/mute @{ username = "dani"; mic = $false } $ed | Out-Null
$vs = (Call GET "/guilds/$($g.id)/voice-states" $null $ed) | Where-Object { $_.user.username -eq "dani" }
if ($vs.forced_mic) { throw "desmutar deveria limpar forced_mic" }
Call PUT /voice/state @{ channel_id = $null } $dan | Out-Null
"voz: mute de moderador visível, desmutar limpa, 403 sem permissão"
"FEATURES OK"
