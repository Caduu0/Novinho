Cópia de webrtc-sys 0.3.55 com uma alteração: `AudioTrack::set_volume(double)` (audio_track.h/.cpp/.rs),
chama `AudioTrackInterface::GetSource()->SetVolume()` para ajustar o volume de uma pessoa só para quem ouve.

Também: `novinho_set_mic_gain(double)` (adm_proxy.cpp) multiplica as amostras do microfone antes do WebRTC (volume do microfone 0 a 200 %).
