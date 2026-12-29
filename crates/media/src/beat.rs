use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

#[derive(Clone)]
pub struct AudioSignals {
    pub beat_energy: Arc<AtomicU32>,
    pub beat_hit: Arc<AtomicU32>,
    pub hype_level: Arc<AtomicU32>,
}

impl AudioSignals {
    pub fn new() -> Self {
        Self {
            beat_energy: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            beat_hit: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            hype_level: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
        }
    }

    pub fn read(&self) -> (f32, f32, f32) {
        (
            f32::from_bits(self.beat_energy.load(Ordering::Relaxed)),
            f32::from_bits(self.beat_hit.load(Ordering::Relaxed)),
            f32::from_bits(self.hype_level.load(Ordering::Relaxed)),
        )
    }

    fn clear(&self) {
        self.beat_energy.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.beat_hit.store(0.0_f32.to_bits(), Ordering::Relaxed);
        self.hype_level.store(0.0_f32.to_bits(), Ordering::Relaxed);
    }
}

/// Real-time WASAPI loopback bass/transient/drop analyzer.
/// Computes:
/// - `beat_energy`: fast bass-weighted envelope (0..1)
/// - `beat_hit`: crisp onset spike on kicks/808s/drops (0..1)
/// - `hype_level`: climax/drop detector comparing short-term energy vs rolling baseline (0..1)
/// Idles at 0% CPU when disabled.
pub fn run_beat_loop(enabled: Arc<AtomicBool>, signals: AudioSignals) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    loop {
        if !enabled.load(Ordering::Relaxed) {
            signals.clear();
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }

        if capture_loop(&enabled, &signals).is_err() {
            signals.clear();
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

fn capture_loop(enabled: &AtomicBool, signals: &AudioSignals) -> windows::core::Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix_format = audio_client.GetMixFormat()?;
        let channels = (*mix_format).nChannels.max(1) as usize;
        let bits = (*mix_format).wBitsPerSample;
        let sample_rate = (*mix_format).nSamplesPerSec.max(8000) as f32;

        // Simple 1-pole low-pass (~165 Hz) to isolate punchy kicks & 808 bass drops
        let dt = 1.0 / sample_rate;
        let rc = 1.0 / (2.0 * std::f32::consts::PI * 165.0);
        let lp_alpha = (dt / (rc + dt)).clamp(0.01, 0.99);

        audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            400_000, // 40ms buffer
            0,
            mix_format,
            None,
        )?;
        let capture: IAudioCaptureClient = audio_client.GetService()?;
        audio_client.Start()?;

        let mut lp_state = 0.0_f32;
        let mut smoothed_energy = 0.0_f32;
        let mut bass_baseline = 0.06_f32;
        let mut short_energy = 0.0_f32;
        let mut long_baseline = 0.08_f32;
        let mut hit_impulse = 0.0_f32;
        let mut hype_smoothed = 0.0_f32;

        while enabled.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(14));
            let mut packet_len = capture.GetNextPacketSize()?;
            let mut frame_bass_sq = 0.0_f32;
            let mut frame_full_sq = 0.0_f32;
            let mut cnt = 0usize;

            while packet_len > 0 {
                let mut data_ptr = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                capture.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)?;
                if !data_ptr.is_null() && num_frames > 0 && bits == 32 {
                    let samples = std::slice::from_raw_parts(
                        data_ptr as *const f32,
                        num_frames as usize * channels,
                    );
                    let mut i = 0usize;
                    while i < samples.len() {
                        let mono = if channels >= 2 {
                            (samples[i] + samples[i + 1]) * 0.5
                        } else {
                            samples[i]
                        };
                        lp_state += lp_alpha * (mono - lp_state);
                        frame_bass_sq += lp_state * lp_state;
                        frame_full_sq += mono * mono;
                        cnt += 1;
                        i += channels;
                    }
                }
                capture.ReleaseBuffer(num_frames)?;
                packet_len = capture.GetNextPacketSize()?;
            }

            if cnt > 0 {
                let bass_rms = (frame_bass_sq / cnt as f32).sqrt();
                let full_rms = (frame_full_sq / cnt as f32).sqrt();
                let combined = (bass_rms * 2.1 + full_rms * 0.95).clamp(0.0, 1.5);

                // Smooth bass energy envelope
                let norm_energy = (combined * 2.2).clamp(0.0, 1.0);
                smoothed_energy = if norm_energy > smoothed_energy {
                    smoothed_energy * 0.35 + norm_energy * 0.65
                } else {
                    smoothed_energy * 0.84 + norm_energy * 0.16
                };

                // Detect sharp kick/drop transients over slow rolling bass average
                let ratio = bass_rms / bass_baseline.max(0.025);
                if ratio > 1.38 && bass_rms > 0.045 {
                    let strength = ((ratio - 1.28) * 1.15).clamp(0.25, 1.0);
                    if strength > hit_impulse {
                        hit_impulse = strength;
                    }
                }
                bass_baseline = bass_baseline * 0.965 + bass_rms * 0.035;

                // Climax / exciting drop detector: short-term loudness vs ~10s baseline + absolute punch
                short_energy = short_energy * 0.90 + full_rms * 0.10;
                long_baseline = (long_baseline * 0.994 + full_rms * 0.006).max(0.03);
                let rel_surge = ((short_energy / long_baseline) - 0.95) * 1.45;
                let abs_loud = (short_energy * 4.2 - 0.35).clamp(0.0, 1.0);
                let hype_target = (rel_surge.clamp(0.0, 1.0) * 0.62 + abs_loud * 0.48 + hit_impulse * 0.25).clamp(0.0, 1.0);
                hype_smoothed = if hype_target > hype_smoothed {
                    hype_smoothed * 0.68 + hype_target * 0.32
                } else {
                    hype_smoothed * 0.93 + hype_target * 0.07
                };
            }

            hit_impulse *= 0.78;
            if hit_impulse < 0.01 {
                hit_impulse = 0.0;
            }

            signals.beat_energy.store(smoothed_energy.to_bits(), Ordering::Relaxed);
            signals.beat_hit.store(hit_impulse.to_bits(), Ordering::Relaxed);
            signals.hype_level.store(hype_smoothed.to_bits(), Ordering::Relaxed);
        }

        let _ = audio_client.Stop();
    }
    Ok(())
}
