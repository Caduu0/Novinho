# Abre um SEGUNDO cliente logado como bia (precisa de dev-server + seed-dev rodando) para testar voz
# sozinho: um app fala, o outro ouve. Use fones para nao dar eco. Sessao e pipe separados do app principal.
param([string]$Base = "http://127.0.0.1:8080", [string]$Exe = "D:\Novinho\target\debug\novinho.exe")
$ErrorActionPreference = "Stop"
$b = Invoke-RestMethod -Method Post -Uri "$Base/auth/login" -ContentType 'application/json' -Body (@{ username = 'bia'; password = 'senha-12345' } | ConvertTo-Json)
$dir = Join-Path $env:TEMP "novinho-bia"
New-Item -ItemType Directory -Force (Join-Path $dir "Novinho") | Out-Null
[IO.File]::WriteAllText((Join-Path $dir "Novinho\session.json"), (@{ server = $Base; token = $b.token } | ConvertTo-Json -Compress))
$env:APPDATA = $dir        # outra pasta de sessao
$env:USERNAME = "bia-teste" # outro nome de pipe => nao cai na instancia unica
Start-Process $Exe -WindowStyle Hidden
"segundo cliente (bia) aberto; sessao em $dir"
