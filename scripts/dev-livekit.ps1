# LiveKit local para testar voz (chaves devkey/secret, as mesmas do dev-server.ps1). Docker precisa estar rodando.
docker rm -f novinho-test-lk 2>$null | Out-Null
docker run -d --name novinho-test-lk -p 7880:7880 -p 7881:7881 -p 7882:7882/udp livekit/livekit-server --dev --bind 0.0.0.0 --node-ip 127.0.0.1 | Out-Null
Start-Sleep 3
docker logs novinho-test-lk 2>&1 | Select-Object -Last 3
