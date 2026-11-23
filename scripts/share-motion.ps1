# Mede quadros/s e tamanho recebidos de uma transmissão (use com um vídeo/jogo em movimento na tela).
# Precisa do LiveKit de teste (novinho-test-lk na 7880). Uso: scripts\share-motion.ps1 -Res 1080 -Fps 60
param([int]$Res = 1080, [int]$Fps = 60, [int]$Secs = 28)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot)
$exe = "target\release\examples\share_test.exe"
function B64($b) { [Convert]::ToBase64String($b).TrimEnd('=').Replace('+', '-').Replace('/', '_') }
function Token($id) {
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $h = B64 ([Text.Encoding]::UTF8.GetBytes('{"alg":"HS256","typ":"JWT"}'))
    $p = @{ iss = "devkey"; sub = $id; name = $id; nbf = $now - 60; exp = $now + 3600
            video = @{ room = "share-motion"; roomJoin = $true; canPublish = $true; canSubscribe = $true } } | ConvertTo-Json -Compress -Depth 5
    $hm = New-Object Security.Cryptography.HMACSHA256 (, [Text.Encoding]::UTF8.GetBytes("secret"))
    "$h.$(B64 ([Text.Encoding]::UTF8.GetBytes($p))).$(B64 ($hm.ComputeHash([Text.Encoding]::UTF8.GetBytes("$h.$(B64 ([Text.Encoding]::UTF8.GetBytes($p)))"))))"
}
$url = "ws://127.0.0.1:7880"
$w = Start-Process $exe -ArgumentList $url, (Token "espectador"), "watch", ($Secs - 2) -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\mm-watch.txt"
Start-Sleep 3
$s = Start-Process $exe -ArgumentList $url, (Token "transmissor"), "share", $Res, $Fps, ($Secs - 5) -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\mm-share.txt"
$w.WaitForExit(); $s.WaitForExit()
(Select-String -Path "$env:TEMP\mm-watch.txt" -Pattern "QUADROS").Line
