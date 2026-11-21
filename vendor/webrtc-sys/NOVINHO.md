Cópia de webrtc-sys 0.3.55 com uma alteração: `AudioTrack::set_volume(double)` (audio_track.h/.cpp/.rs),
chama `AudioTrackInterface::GetSource()->SetVolume()` para ajustar o volume de uma pessoa só para quem ouve.
