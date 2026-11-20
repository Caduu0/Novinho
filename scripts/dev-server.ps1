# Sobe o servidor local contra o Postgres de teste (docker, porta 55432). Banco limpo a cada chamada com -Reset.
param([switch]$Reset)
$env:Path += ";$env:USERPROFILE\.cargo\bin"
Set-Location (Split-Path $PSScriptRoot)
Get-Process novinho-server -ErrorAction SilentlyContinue | Stop-Process -Force
if ($Reset) { docker exec novinho-test-pg psql -U postgres -c "DROP DATABASE IF EXISTS novinho WITH (FORCE)" | Out-Null; docker exec novinho-test-pg psql -U postgres -c "CREATE DATABASE novinho" | Out-Null }
$env:DATABASE_URL = "postgres://postgres:pw@127.0.0.1:55432/novinho"
$env:BIND = "127.0.0.1:8080"; $env:BOOTSTRAP_INVITE = "boot"
$env:LIVEKIT_URL = "ws://127.0.0.1:7880"; $env:LIVEKIT_API_KEY = "devkey"; $env:LIVEKIT_API_SECRET = "secret"
Start-Process -FilePath .\target\debug\novinho-server.exe -WindowStyle Hidden -RedirectStandardOutput "$env:TEMP\novinho-server.log" -RedirectStandardError "$env:TEMP\novinho-server.err"
Start-Sleep 2
(Invoke-RestMethod http://127.0.0.1:8080/health) | ConvertTo-Json -Compress
