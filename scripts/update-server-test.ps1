# Servidor local de "versão nova" para testar a atualização do app (use com NOVINHO_UPDATE_DEV=1).
# Serve %TEMP%\upd-latest.json e %TEMP%\upd-payload.exe em http://127.0.0.1:8099 até ser fechado.
$l = New-Object Net.HttpListener
$l.Prefixes.Add("http://127.0.0.1:8099/")
$l.Start()
while ($true) {
    $c = $l.GetContext()
    $p = if ($c.Request.Url.AbsolutePath -like "*latest.json") { "$env:TEMP\upd-latest.json" } else { "$env:TEMP\upd-payload.exe" }
    $b = [IO.File]::ReadAllBytes($p)
    $c.Response.ContentLength64 = $b.Length
    $c.Response.OutputStream.Write($b, 0, $b.Length)
    $c.Response.Close()
}
