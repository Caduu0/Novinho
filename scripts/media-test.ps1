# Testa anexos (um e varios), Galeria, Lixeira (filtro e esvaziar) e as subabas dos Logs contra o Postgres de teste (docker, porta 55432).
# Usa um banco só dele (novinho_media) e não mexe na sessão do app. Rode antes: cargo build -p novinho-server
param([int]$Port = 8091, [switch]$KeepServer)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot)
$Base = "http://127.0.0.1:$Port"
docker exec novinho-test-pg psql -q -U postgres -c "DROP DATABASE IF EXISTS novinho_media WITH (FORCE)" -c "CREATE DATABASE novinho_media" | Out-Null
$env:DATABASE_URL = "postgres://postgres:pw@127.0.0.1:55432/novinho_media"
$env:BIND = "127.0.0.1:$Port"; $env:BOOTSTRAP_INVITE = "boot-media-1234"; $env:PUBLIC_URL = $Base
Remove-Item env:SMTP_HOST, env:LIVEKIT_URL -ErrorAction SilentlyContinue
$server = Start-Process .\target\debug\novinho-server.exe -WindowStyle Hidden -PassThru -RedirectStandardOutput "$env:TEMP\media-server.log" -RedirectStandardError "$env:TEMP\media-server.err"
Add-Type -AssemblyName System.Net.Http
$http = [Net.Http.HttpClient]::new()

function Call($m, $p, $body, $tok) {
    $h = @{}; if ($tok) { $h.Authorization = "Bearer $tok" }
    $a = @{ Method = $m; Uri = "$Base$p"; Headers = $h; ContentType = "application/json; charset=utf-8" }
    if ($body) { $a.Body = [Text.Encoding]::UTF8.GetBytes(($body | ConvertTo-Json)) }
    $r = Invoke-RestMethod @a
    $r | ForEach-Object { $_ }
}
function Raw($m, $p, [byte[]]$bytes, $tok) {
    $q = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::new($m), "$Base$p")
    if ($tok) { $q.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new("Bearer", $tok) }
    if ($bytes) { $q.Content = [Net.Http.ByteArrayContent]::new($bytes) }
    $r = $http.SendAsync($q).Result
    @{ code = [int]$r.StatusCode; bytes = $r.Content.ReadAsByteArrayAsync().Result }
}
function Send($cid, $name, [byte[]]$data, $tok, $text = "") {
    $json = [Text.Encoding]::UTF8.GetBytes((@{ name = $name; content = $text } | ConvertTo-Json -Compress))
    $ms = [IO.MemoryStream]::new()
    $ms.Write([BitConverter]::GetBytes([uint32]$json.Length), 0, 4); $ms.Write($json, 0, $json.Length); $ms.Write($data, 0, $data.Length)
    $r = Raw POST "/channels/$cid/attachments" $ms.ToArray() $tok
    if ($r.code -eq 200) { $r.msg = [Text.Encoding]::UTF8.GetString($r.bytes) | ConvertFrom-Json }
    $r
}
# varios arquivos numa mensagem: $files = lista de @(nome, bytes); $meta troca o JSON (para testar envio torto)
function SendMany($cid, $files, $tok, $text = "", $meta = $null) {
    if (-not $meta) { $meta = @{ content = $text; files = @($files | ForEach-Object { @{ name = $_[0]; size = $_[1].Length } }) } }
    $json = [Text.Encoding]::UTF8.GetBytes(($meta | ConvertTo-Json -Compress -Depth 4))
    $ms = [IO.MemoryStream]::new()
    $ms.Write([BitConverter]::GetBytes([uint32]$json.Length), 0, 4); $ms.Write($json, 0, $json.Length)
    foreach ($f in $files) { $b = [byte[]]$f[1]; $ms.Write($b, 0, $b.Length) }
    $r = Raw POST "/channels/$cid/attachments/batch" $ms.ToArray() $tok
    if ($r.code -eq 200) { $r.res = [Text.Encoding]::UTF8.GetString($r.bytes) | ConvertFrom-Json }
    $r
}
# uma pagina filtrada por origem
function List($kind, $tok, $trash = "false", $images = "true", $page = 0) { @(Call GET "/admin/media?trash=$trash&images=$images&page=$page&kind=$kind" $null $tok) }
function EmptyTrash($password, $tok) {
    $body = [Text.Encoding]::UTF8.GetBytes((@{ password = $password } | ConvertTo-Json -Compress))
    $q = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::Post, "$Base/admin/trash/empty")
    $q.Headers.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new("Bearer", $tok)
    $q.Content = [Net.Http.ByteArrayContent]::new($body)
    $q.Content.Headers.ContentType = [Net.Http.Headers.MediaTypeHeaderValue]::new("application/json")
    [int]$http.SendAsync($q).Result.StatusCode
}
function CountRows($where) { [int](docker exec novinho-test-pg psql -U postgres -d novinho_media -Atc "SELECT count(*) FROM media WHERE $where") }
function Check($ok, $what) { if (-not $ok) { throw "FALHOU: $what" }; "ok  $what" }
function Status($m, $p, $tok) { (Raw $m $p $null $tok).code }
function Png($size, $mark = 1) { $b = [byte[]]::new($size); $b[0] = 0x89; $b[1] = 0x50; $b[2] = 0x4E; $b[3] = 0x47; $b[10] = $mark; , $b }
function Gallery($tok, $images = "true") { @(Call GET "/admin/media?images=$images" $null $tok) }
function Trash($tok, $images = "true") { @(Call GET "/admin/media?trash=true&images=$images" $null $tok) }
function Msg($cid, $id, $tok) { Call GET "/channels/$cid/messages" $null $tok | Where-Object { $_.id -eq $id } }

try {
    foreach ($i in 1..40) { try { Invoke-RestMethod "$Base/health" | Out-Null; break } catch { Start-Sleep -Milliseconds 250 } }
    $pw = "senha-12345"
    $dono = (Call POST /auth/register @{ username = "dono"; password = $pw; email = "dono@t.test"; invite = "boot-media-1234" }).token
    $toks = @{}
    foreach ($n in "ana", "adm") {
        $inv = Call POST /admin/invites @{ uses = 1 } $dono
        $toks[$n] = (Call POST /auth/register @{ username = $n; password = $pw; email = "$n@t.test"; invite = $inv.code }).token
    }
    $ana = $toks.ana; $adm = $toks.adm
    Call PUT /admin/users/adm/role @{ role = "admin" } $dono | Out-Null
    $g = @(Call GET /guilds $null $dono)[0]
    $geral = (Call GET "/guilds/$($g.id)/channels" $null $dono | Where-Object name -eq geral).id

    # --- limites e tipos ---
    $big = Png (2MB + 1)
    Check ((Send $geral "a.png" $big $ana).code -eq 400) "membro: mais de 2 MB é recusado"
    Check ((Send $geral "virus.exe" ([byte[]](1, 2, 3)) $ana).code -eq 400) "membro: programa é recusado"
    Check ((Send $geral "virus.exe. " ([byte[]](1, 2, 3)) $ana).code -eq 400) "membro: ponto no fim não disfarça"
    Check ((Send $geral "a.png" $big $adm).code -eq 400) "admin base não ignora limites"
    Check ((Send $geral "a.png" $big $dono).code -eq 200) "dono manda acima de 2 MB"
    Check ((Send $geral "prog.exe" ([byte[]](1, 2, 3)) $dono).code -eq 200) "dono manda qualquer tipo"
    Check ((Send $geral "x.bin" ([byte[]]::new(25MB + 1)) $dono).code -ne 200) "ninguém passa de 25 MB"
    $max = Send $geral "cheio.bin" ([byte[]]::new(25MB)) $dono
    Check ($max.code -eq 200) "25 MB exatos passam"
    $foto = Send $geral "..\..\foto.png" (Png 5000) $ana "olha isso"
    Check ($foto.code -eq 200 -and $foto.msg.attachment.name -eq "foto.png" -and $foto.msg.attachment.image) "imagem enviada, nome limpo"
    $doc = Send $geral "nota.pdf" ([byte[]](37, 80, 68, 70)) $ana
    Check ($doc.code -eq 200 -and -not $doc.msg.attachment.image -and $doc.msg.content -eq "") "arquivo sem texto"
    $aid = $foto.msg.attachment.id
    $d = Raw GET "/attachments/$aid" $null $ana
    Check ($d.code -eq 200 -and $d.bytes.Length -eq 5000) "baixa os mesmos bytes"
    Check ((Status GET "/attachments/$aid" $null) -eq 401) "sem login não baixa"
    Check ((Msg $geral $foto.msg.id $ana).attachment.name -eq "foto.png") "listagem traz o anexo"
    Call PATCH "/channels/$geral/messages/$($doc.msg.id)" @{ content = "" } $ana | Out-Null
    "ok  mensagem com anexo pode ficar sem texto"

    # --- canal restrito ---
    $sec = (Call POST "/guilds/$($g.id)/channels" @{ name = "secreto"; kind = "text" } $dono).id
    $segredo = Send $sec "segredo.png" (Png 100 7) $dono
    Call PUT "/channels/$sec/access" @{ subjects = @(@{ kind = "role"; id = 1 }) } $dono | Out-Null
    Check ((Status GET "/attachments/$($segredo.msg.attachment.id)" $ana) -eq 404) "canal restrito: não baixa"
    Check ((Send $sec "a.png" (Png 100) $ana).code -eq 404) "canal restrito: não envia"

    # --- permissões do painel ---
    foreach ($t in @($ana, $adm)) { Check ((Status GET "/admin/media?images=true" $t) -eq 403) "sem permissão não vê a Galeria" }
    Check ((Status GET "/admin/media?trash=true&images=true" $adm) -eq 403) "sem permissão não vê a Lixeira"
    Check ((Status POST "/admin/media/media/$aid/trash" $adm) -eq 403) "sem permissão não move"

    # --- Galeria -> Lixeira -> volta ---
    Check (@(Gallery $dono | Where-Object { $_.id -eq $aid }).Count -eq 1) "anexo aparece na Galeria"
    Check (@(Gallery $dono "false" | Where-Object { $_.name -eq "nota.pdf" }).Count -eq 1) "arquivo aparece na subaba Arquivos"
    Check ((Status DELETE "/admin/trash/$aid" $dono) -eq 404) "não apaga de vez o que não está na Lixeira"
    Check ((Status POST "/admin/media/media/$aid/trash" $dono) -eq 204) "move para a Lixeira"
    $m = Msg $geral $foto.msg.id $ana
    Check ($m.attachment.removed -and $m.attachment.name -eq "" -and $m.content -eq "olha isso") "no chat vira removida, sem nome"
    Check ((Status GET "/attachments/$aid" $ana) -eq 404) "anexo na Lixeira não baixa pelo chat"
    Check ((Status POST "/admin/trash/$aid/restore" $dono) -eq 204) "recupera"
    Check (-not (Msg $geral $foto.msg.id $ana).attachment.removed) "volta para a mensagem"

    # --- liberando abas por cargo: vê, move e recupera, mas não apaga de vez ---
    $cargo = Call POST /admin/roles @{ name = "Curador"; color = "#10b981"; perms = @("admin_panel", "admin_tab_gallery", "admin_tab_trash") } $dono
    Call PUT "/admin/users/adm/roles/$($cargo.id)" $null $dono | Out-Null
    Check ((Status POST "/admin/media/media/$aid/trash" $adm) -eq 204) "cargo com Galeria move"
    Check ((Status DELETE "/admin/trash/$aid" $adm) -eq 403) "quem não é dono não apaga de vez"
    Check ((Status GET "/admin/media/media/$aid" $adm) -eq 200) "cargo com Lixeira vê a miniatura"
    Check ((Status DELETE "/admin/trash/$aid" $dono) -eq 204) "dono apaga de vez"
    $left = docker exec novinho-test-pg psql -U postgres -d novinho_media -Atc "SELECT count(*) FROM media WHERE id = $aid"
    Check ($left -eq "0") "bytes saíram do banco"
    Check ((Msg $geral $foto.msg.id $ana).attachment.removed) "mensagem continua como removida"

    # --- nada some sozinho: mensagem, canal e categoria ---
    Call DELETE "/channels/$geral/messages/$($doc.msg.id)" $null $ana | Out-Null
    Check (@(Trash $dono "false" | Where-Object { $_.name -eq "nota.pdf" }).Count -eq 1) "apagar a mensagem manda o arquivo à Lixeira"
    Call DELETE "/channels/$sec" $null $dono | Out-Null
    Check (@(Trash $dono | Where-Object { $_.name -eq "segredo.png" }).Count -eq 1) "excluir o canal manda a imagem à Lixeira"
    $cat = Call POST "/guilds/$($g.id)/categories" @{ name = "Temp" } $dono
    $tmp = (Call POST "/guilds/$($g.id)/channels" @{ name = "tmp"; kind = "text"; category_id = $cat.id } $dono).id
    Send $tmp "da-categoria.png" (Png 100 8) $ana | Out-Null
    Call DELETE "/categories/$($cat.id)" $null $dono | Out-Null
    $c = Trash $dono | Where-Object { $_.name -eq "da-categoria.png" }
    Check ($null -ne $c) "excluir a categoria manda a imagem à Lixeira"
    Call POST "/admin/trash/$($c.id)/restore" $null $dono | Out-Null
    Check (@(Gallery $dono | Where-Object { $_.name -eq "da-categoria.png" }).Count -eq 1) "sem mensagem, volta só para a Galeria"

    # --- foto de perfil ---
    $anaId = (Call GET /me $null $ana).id
    Check ((Raw PUT /me/avatar (Png 200 1) $ana).code -eq 204) "foto 1"
    Raw PUT /me/avatar (Png 300 2) $ana | Out-Null
    $velha = @(Trash $dono | Where-Object { $_.kind -eq "avatar" })
    Check ($velha.Count -eq 1 -and $velha[0].size -eq 200) "foto trocada vai para a Lixeira"
    Call POST "/admin/trash/$($velha[0].id)/restore" $null $dono | Out-Null
    Check ((Raw GET "/users/$anaId/avatar" $null $ana).bytes.Length -eq 300) "com outra foto no lugar, não substitui"
    Check (@(Gallery $dono | Where-Object { $_.source -eq "media" -and $_.kind -eq "avatar" }).Count -eq 1) "a antiga fica na Galeria"
    Check ((Status POST "/admin/media/avatar/$anaId/trash" $dono) -eq 204) "move a foto em uso"
    Check ((Status GET "/users/$anaId/avatar" $ana) -eq 404) "perfil fica sem foto"
    $nova = Trash $dono | Where-Object { $_.kind -eq "avatar" -and $_.size -eq 300 }
    Call POST "/admin/trash/$($nova.id)/restore" $null $dono | Out-Null
    Check ((Raw GET "/users/$anaId/avatar" $null $ana).bytes.Length -eq 300) "sem outra foto, volta ao perfil"
    Raw PUT /me/banner (Png 400 3) $ana | Out-Null
    Raw DELETE /me/banner $null $ana | Out-Null
    Check (@(Trash $dono | Where-Object { $_.kind -eq "banner" }).Count -eq 1) "banner removido vai para a Lixeira"

    # --- prints das melhorias ---
    $imp = Call POST /admin/improvements @{ body = "teste"; kind = "bug" } $dono
    Raw POST "/admin/improvements/$($imp.id)/files?name=um.png" (Png 500 4) $dono | Out-Null
    Raw POST "/admin/improvements/$($imp.id)/files?name=dois.png" (Png 600 5) $dono | Out-Null
    $um = Gallery $dono | Where-Object { $_.name -eq "um.png" }
    Check ($um.source -eq "print") "print aparece na Galeria"
    Check ((Status POST "/admin/media/print/$($um.id)/trash" $dono) -eq 204) "move o print"
    Call DELETE "/admin/improvements/$($imp.id)" $null $dono | Out-Null
    Check (@(Trash $dono | Where-Object { $_.kind -eq "print" -and $_.owner -eq "dono" }).Count -eq 2) "excluir o pedido guarda os prints, com o autor"
    $log = @(Call GET "/admin/logs?action=message_delete" $null $dono)
    Check (@($log | Where-Object { $_.detail -like "*anexo nota.pdf*" }).Count -eq 1) "log da mensagem apagada diz qual era o anexo"

    # --- excluir a conta ---
    Call DELETE /admin/users/ana $null $dono | Out-Null
    Check (@(Trash $dono | Where-Object { $_.kind -eq "avatar" -and $_.owner -eq "ana" -and $_.size -eq 300 }).Count -eq 1) "conta excluída: foto vai para a Lixeira"

    # --- subabas dos logs ---
    $activity = @("voice_join", "voice_leave", "login_ok", "message_edit", "message_delete")
    $act = @(Call GET "/admin/logs?category=activity&limit=200" $null $dono)
    $admin = @(Call GET "/admin/logs?category=admin&limit=200" $null $dono)
    $all = @(Call GET "/admin/logs?limit=200" $null $dono)
    Check ($act.Count -gt 0 -and @($act | Where-Object { $activity -notcontains $_.action }).Count -eq 0) "Atividade só tem uso do dia a dia"
    Check ($admin.Count -gt 0 -and @($admin | Where-Object { $activity -contains $_.action }).Count -eq 0) "Administrativos não tem atividade"
    Check ($act.Count + $admin.Count -eq $all.Count) "as duas subabas somam Todos"
    foreach ($a in "media_trash", "media_restore", "media_purge") { Check (@($admin | Where-Object action -eq $a).Count -gt 0) "log $a" }

    # --- varios anexos numa mensagem ---
    $inv = Call POST /admin/invites @{ uses = 1 } $dono
    $bia = (Call POST /auth/register @{ username = "bia"; password = $pw; email = "bia@t.test"; invite = $inv.code }).token
    $arqs = @(@("lote-um.png", (Png 1000 11)), @("doc.pdf", [byte[]](37, 80, 68, 70)), @("virus.exe", [byte[]](1, 2, 3)), @("enorme.png", (Png (2MB + 1) 12)), @("lote-dois.png", (Png 1200 13)), @("vazio.txt", [byte[]]::new(0)))
    $lote = SendMany $geral $arqs $bia "varios"
    Check ($lote.code -eq 200 -and @($lote.res.message.attachments).Count -eq 3) "lote: os que passam vão numa mensagem só"
    Check ((($lote.res.message.attachments | ForEach-Object name) -join ",") -eq "lote-um.png,doc.pdf,lote-dois.png") "lote: mantém a ordem do envio"
    Check ($lote.res.message.attachment.name -eq "lote-um.png") "lote: o campo antigo (app 0.7.2) é o primeiro"
    Check ((($lote.res.rejected | ForEach-Object name) -join ",") -eq "virus.exe,enorme.png,vazio.txt") "lote: diz o que ficou de fora"
    Check (@($lote.res.rejected | Where-Object { -not $_.reason }).Count -eq 0) "lote: cada recusa tem o motivo"
    $mid = $lote.res.message.id
    $lida = Msg $geral $mid $bia
    Check (@($lida.attachments).Count -eq 3 -and $lida.content -eq "varios") "lote: a listagem traz todos"
    $d = Raw GET "/attachments/$($lida.attachments[2].id)" $null $bia
    Check ($d.code -eq 200 -and $d.bytes.Length -eq 1200 -and $d.bytes[10] -eq 13) "lote: cada um baixa os próprios bytes"
    $nada = SendMany $geral @(@("a.exe", [byte[]](1, 1)), @("b.bat", [byte[]](2, 2))) $bia "so recusados"
    Check ($nada.code -eq 200 -and $null -eq $nada.res.message -and @($nada.res.rejected).Count -eq 2) "lote todo recusado não cria mensagem"
    Check (@(Call GET "/channels/$geral/messages" $null $bia | Where-Object content -eq "so recusados").Count -eq 0) "e nada aparece no chat"
    $onze = @(1..11 | ForEach-Object { , @("f$_.txt", [byte[]](65, $_)) })
    Check (@((SendMany $geral $onze[0..9] $bia).res.message.attachments).Count -eq 10) "lote: 10 arquivos passam"
    Check ((SendMany $geral $onze $bia).code -eq 400) "lote: 11 arquivos são recusados"
    $torto = @{ content = ""; files = @(@{ name = "a.txt"; size = 99 }) }
    Check ((SendMany $geral @(, @("a.txt", [byte[]](1, 2, 3))) $bia "" $torto).code -eq 400) "lote: tamanho declarado errado é recusado"
    $cinco = @(1..5 | ForEach-Object { , @("g$_.bin", [byte[]]::new(21MB)) })
    Check ((SendMany $geral $cinco $dono).code -ne 200) "lote: mais de 100 MB somados é recusado"
    $quatro = @(1..4 | ForEach-Object { , @("h$_.bin", [byte[]]::new(24MB)) })
    Check (@((SendMany $geral $quatro $dono).res.message.attachments).Count -eq 4) "lote: 96 MB somados passam para o dono"
    $soDono = (Call POST "/guilds/$($g.id)/channels" @{ name = "so-dono"; kind = "text" } $dono).id
    Call PUT "/channels/$soDono/access" @{ subjects = @(@{ kind = "role"; id = 1 }) } $dono | Out-Null
    Check ((SendMany $soDono @(, @("a.png", (Png 100))) $bia).code -eq 404) "lote: canal restrito não recebe"
    Check ((Status POST "/admin/media/media/$($lida.attachments[0].id)/trash" $dono) -eq 204) "lote: move só um para a Lixeira"
    $depois = Msg $geral $mid $bia
    Check ($depois.attachments[0].removed -and -not $depois.attachments[1].removed -and -not $depois.attachments[2].removed) "lote: só aquele vira removido"
    Call DELETE "/channels/$geral/messages/$mid" $null $bia | Out-Null
    Check (@(Trash $dono | Where-Object { $_.name -in "lote-um.png", "lote-dois.png" }).Count -eq 2 -and @(Trash $dono "false" | Where-Object name -eq "doc.pdf").Count -eq 1) "lote: apagar a mensagem guarda todos na Lixeira"

    # --- filtro por origem (vale para a lista inteira, não só a página) ---
    $biaId = (Call GET /me $null $bia).id
    Raw PUT /me/avatar (Png 210 21) $bia | Out-Null
    Raw PUT /me/banner (Png 220 22) $bia | Out-Null
    $imp2 = Call POST /admin/improvements @{ body = "filtro"; kind = "bug" } $dono
    Raw POST "/admin/improvements/$($imp2.id)/files?name=filtro.png" (Png 230 23) $dono | Out-Null
    foreach ($i in 1..3) { SendMany $geral @(1..10 | ForEach-Object { , @("muitas$i-$_.png", (Png 64 30)) }) $dono | Out-Null }
    $p0 = @(List "" $dono)
    Check ($p0.Count -eq 24 -and @($p0 | Where-Object kind -ne "chat").Count -eq 0) "sem filtro, a 1ª página só tem o que é novo"
    foreach ($k in "avatar", "banner", "print") {
        $l = @(List $k $dono)
        Check ($l.Count -gt 0 -and @($l | Where-Object kind -ne $k).Count -eq 0) "Galeria: filtro $k acha na 1ª página"
    }
    $c0 = @(List "chat" $dono); $c1 = @(List "chat" $dono "false" "true" 1)
    Check ($c0.Count -eq 24 -and $c1.Count -gt 0 -and @(($c0 + $c1) | Where-Object kind -ne "chat").Count -eq 0) "Galeria: filtro chat pagina certo"
    Check ((Status GET "/admin/media?images=true&kind=tudo" $dono) -eq 400) "origem inventada é recusada"
    Call POST "/admin/media/avatar/$biaId/trash" $null $dono | Out-Null
    Call POST "/admin/media/banner/$biaId/trash" $null $dono | Out-Null
    foreach ($k in "chat", "avatar", "banner", "print") {
        $l = @(List $k $dono "true")
        Check ($l.Count -gt 0 -and @($l | Where-Object kind -ne $k).Count -eq 0) "Lixeira: filtro $k"
    }

    # --- esvaziar a Lixeira ---
    $naLixeira = CountRows "trashed_at IS NOT NULL"
    $emUso = CountRows "trashed_at IS NULL"
    Check ($naLixeira -gt 0) "há $naLixeira itens na Lixeira"
    Check ((EmptyTrash $pw $adm) -eq 403) "quem não é dono não esvazia, nem com a própria senha"
    Check ((EmptyTrash "senha-errada" $dono) -eq 400) "dono com senha errada não esvazia"
    Check ((CountRows "trashed_at IS NOT NULL") -eq $naLixeira) "nada foi apagado"
    Check ((EmptyTrash $pw $dono) -eq 204) "dono com a senha certa esvazia"
    Check ((CountRows "trashed_at IS NOT NULL") -eq 0 -and @(Trash $dono).Count -eq 0 -and @(Trash $dono "false").Count -eq 0) "Lixeira vazia (imagens e arquivos)"
    Check ((CountRows "trashed_at IS NULL") -eq $emUso) "o que está em uso continua"
    foreach ($a in "media_purge_all", "media_purge_all_fail") { Check (@(Call GET "/admin/logs?action=$a" $null $dono).Count -gt 0) "log $a" }
    $codes = @(1..12 | ForEach-Object { EmptyTrash "senha-errada" $dono })
    Check ($codes -contains 429) "muitas senhas erradas: o servidor manda esperar"
    "TUDO CERTO"
}
finally {
    if (-not $KeepServer) { Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
}
