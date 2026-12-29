use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

/// Optional lightweight WASAPI loopback RMS beat energy detector.
/// Idles at 0% CPU when disabled.
pub fn run_beat_loop(enabled: Arc<AtomicBool>, out_energy: Arc<AtomicU32>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    loop {
        if !enabled.load(Ordering::Relaxed) {
            out_energy.store(0.0_f32.to_bits(), Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }

        if let Err(_) = capture_loop(&enabled, &out_energy) {
            out_energy.store(0.0_f32.to_bits(), Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

fn capture_loop(enabled: &AtomicBool, out_energy: &AtomicU32) -> windows::core::Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix_format = audio_client.GetMixFormat()?;
        let channels = (*mix_format).nChannels as usize;
        let bits = (*mix_format).wBitsPerSample;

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

        let mut smoothed = 0.0_f32;
        while enabled.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(16));
            let mut packet_len = capture.GetNextPacketSize()?;
            let mut peak = 0.0_f32;
            while packet_len > 0 {
                let mut data_ptr = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                capture.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)?;
                if !data_ptr.is_null() && num_frames > 0 && bits == 32 {
                    let samples = std::slice::from_raw_parts(
                        data_ptr as *const f32,
                        num_frames as usize * channels.max(1),
                    );
                    let mut sum_sq = 0.0_f32;
                    let step = channels.max(1);
                    let mut cnt = 0usize;
                    let mut i = 0;
                    while i < samples.len() {
                        let s = samples[i];
                        sum_sq += s * s;
                        cnt += 1;
                        i += step * 2;
                    }
                    if cnt > 0 {
                        let rms = (sum_sq / cnt as f32).sqrt();
                        if rms > peak {
                            peak = rms;
                        }
                    }
                }
                capture.ReleaseBuffer(num_frames)?;
                packet_len = capture.GetNextPacketSize()?;
            }

            let target = (peak * 3.8).clamp(0.0, 1.0);
            smoothed = if target > smoothed {
                smoothed * 0.45 + target * 0.55
            } else {
                smoothed * 0.86 + target * 0.14
            };
            out_energy.store(smoothed.to_bits(), Ordering::Relaxed);
        }

        let _ = audio_client.Stop();
    }
    Ok(())
}
