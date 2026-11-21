# Mede CPU (% da máquina) de quem transmite e de quem assiste, por combinação de qualidade.
# Precisa do LiveKit de teste (novinho-test-lk). Usa o build release do exemplo share_test.
$ErrorActionPreference = "Continue"
$env:Path += ";$env:USERPROFILE\.cargo\bin"
Set-Location (Split-Path $PSScriptRoot)
cargo build --release -p novinho-client-voice --example share_test 2>&1 | Out-Null
$ErrorActionPreference = "Stop"
$exe = "target\release\examples\share_test.exe"
$cores = [Environment]::ProcessorCount
function B64($b) { [Convert]::ToBase64String($b).TrimEnd('=').Replace('+', '-').Replace('/', '_') }
function Token($id) {
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $h = B64 ([Text.Encoding]::UTF8.GetBytes('{"alg":"HS256","typ":"JWT"}'))
    $p = @{ iss = "devkey"; sub = $id; name = $id; nbf = $now - 60; exp = $now + 3600
            video = @{ room = "share-test"; roomJoin = $true; canPublish = $true; canSubscribe = $true } } | ConvertTo-Json -Compress -Depth 5
    $hm = New-Object Security.Cryptography.HMACSHA256 (, [Text.Encoding]::UTF8.GetBytes("secret"))
    "$h.$(B64 ([Text.Encoding]::UTF8.GetBytes($p))).$(B64 ($hm.ComputeHash([Text.Encoding]::UTF8.GetBytes("$h.$(B64 ([Text.Encoding]::UTF8.GetBytes($p)))"))))"
}
$url = "ws://127.0.0.1:7880"
"nucleos: $cores"
"{0,-10} {1,14} {2,14}  {3}" -f "qualidade", "transmissor %", "espectador %", "espectador"
foreach ($c in @(@(720,15), @(720,30), @(720,60), @(1080,30), @(1080,60))) {
    $w = Start-Process $exe -ArgumentList $url, (Token "espectador"), "watch", 34 -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\m-watch.txt"
    Start-Sleep 3
    $s = Start-Process $exe -ArgumentList $url, (Token "transmissor"), "share", $c[0], $c[1], 28 -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\m-share.txt"
    $null = $w.Handle; $null = $s.Handle
    Start-Sleep 8
    $s0 = $s.TotalProcessorTime.TotalSeconds; $w0 = $w.TotalProcessorTime.TotalSeconds
    Start-Sleep 15
    $s1 = $s.TotalProcessorTime.TotalSeconds; $w1 = $w.TotalProcessorTime.TotalSeconds
    $sp = ($s1 - $s0) / 15 / $cores * 100; $wp = ($w1 - $w0) / 15 / $cores * 100
    $s.WaitForExit(); $w.WaitForExit()
    $q = (Select-String -Path "$env:TEMP\m-watch.txt" -Pattern "QUADROS").Line
    "{0,-10} {1,14:N1} {2,14:N1}  {3}" -f "$($c[0])p$($c[1])", $sp, $wp, $q
}
