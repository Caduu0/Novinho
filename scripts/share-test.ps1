# Teste ponta a ponta de compartilhar tela: um processo transmite o monitor, outro assiste.
# Precisa do LiveKit de teste (container novinho-test-lk em ws://127.0.0.1:7880, devkey/secret).
param([int]$Res = 720, [int]$Fps = 30, [int]$Secs = 20, [switch]$Release)
$ErrorActionPreference = "Stop"
$env:Path += ";$env:USERPROFILE\.cargo\bin"
function B64($b) { [Convert]::ToBase64String($b).TrimEnd('=').Replace('+', '-').Replace('/', '_') }
function Token($id) {
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $h = B64 ([Text.Encoding]::UTF8.GetBytes('{"alg":"HS256","typ":"JWT"}'))
    $p = @{ iss = "devkey"; sub = $id; name = $id; nbf = $now - 60; exp = $now + 3600
            video = @{ room = "share-test"; roomJoin = $true; canPublish = $true; canSubscribe = $true } } | ConvertTo-Json -Compress -Depth 5
    $pb = B64 ([Text.Encoding]::UTF8.GetBytes($p))
    $hmac = New-Object Security.Cryptography.HMACSHA256 (, [Text.Encoding]::UTF8.GetBytes("secret"))
    $sig = B64 ($hmac.ComputeHash([Text.Encoding]::UTF8.GetBytes("$h.$pb")))
    "$h.$pb.$sig"
}
$mode = if ($Release) { "--release" } else { "" }
$ErrorActionPreference = "Continue"
cargo build -p novinho-client-voice --example share_test $mode 2>&1 | Out-Null
$ErrorActionPreference = "Stop"
$exe = if ($Release) { "target\release\examples\share_test.exe" } else { "target\debug\examples\share_test.exe" }
$url = "ws://127.0.0.1:7880"
$w = Start-Process $exe -ArgumentList $url, (Token "espectador"), "watch", ($Secs + 4) -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\share-watch.txt"
Start-Sleep 3
$s = Start-Process $exe -ArgumentList $url, (Token "transmissor"), "share", $Res, $Fps, $Secs -PassThru -NoNewWindow -RedirectStandardOutput "$env:TEMP\share-share.txt"
$null = $w.Handle; $null = $s.Handle
$w.WaitForExit(); $s.WaitForExit()
"--- transmissor"; Get-Content "$env:TEMP\share-share.txt"
"--- espectador"; Get-Content "$env:TEMP\share-watch.txt"
if ($w.ExitCode -ne 0) { throw "espectador recebeu poucos quadros" }
