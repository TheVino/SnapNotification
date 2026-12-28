//! What the PC is playing, as twelve bars. Samples live only in `ring`, for about 40 ms.
use windows::{
    Win32::{Foundation::*, Media::Audio::*, System::Com::*},
    core::*,
};

pub const BANDS: usize = 12;
/// A power of two, for the Fourier transform.
const SAMPLES: usize = 2048;

/// Listens to the default playback device from `open` until dropped.
pub struct Sound {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    rate: f32,
    ring: Vec<f32>,
}

impl Sound {
    /// COM must be initialized.
    pub fn open() -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let f = *format; // a copy: the structure is packed
            const BUFFER: i64 = 2_000_000; // 200 ms, in units of 100 ns
            let (mode, flags) = (AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK);
            let made = client.Initialize(mode, flags, BUFFER, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            made?;
            // Windows mixes in 32-bit float. Anything else: no bars.
            if f.wBitsPerSample != 32 || f.nChannels == 0 {
                return Err(E_NOTIMPL.into());
            }
            let capture = client.GetService()?;
            client.Start()?;
            let (channels, rate) = (f.nChannels as usize, f.nSamplesPerSec as f32);
            Ok(Sound { client, capture, channels, rate, ring: vec![0.0; SAMPLES] })
        }
    }

    /// The bars for what came since the last call. None is silence.
    pub fn read(&mut self) -> Result<Option<[f32; BANDS]>> {
        let mut any = false;
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !data.is_null() {
                    let length = frames as usize * self.channels;
                    // SAFETY: that many 32-bit floats, ours until ReleaseBuffer.
                    let all = std::slice::from_raw_parts(data as *const f32, length);
                    let one = |c: &[f32]| c.iter().sum::<f32>() / c.len() as f32;
                    self.ring.extend(all.chunks_exact(self.channels).map(one));
                    any = true;
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        self.ring.drain(..self.ring.len() - SAMPLES);
        Ok(any.then(|| bands(&self.ring, self.rate)))
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// Fourier transform in place. The length must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        for k in 0..half {
            let (sin, cos) = (-std::f32::consts::TAU * k as f32 / len as f32).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + half;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        len *= 2;
    }
}

/// Loudness from 0 to 1, low notes first: 60 Hz to 12 kHz, each band the same number of notes.
fn bands(samples: &[f32], rate: f32) -> [f32; BANDS] {
    let n = samples.len();
    let soft = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos();
    let mut re: Vec<f32> = samples.iter().enumerate().map(|(i, s)| s * soft(i)).collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let edge = |band: usize| {
        let hz = 60.0 * 200f32.powf(band as f32 / BANDS as f32);
        ((hz * n as f32 / rate).round() as usize).min(n / 2)
    };
    std::array::from_fn(|band| {
        let (from, to) = (edge(band), edge(band + 1).max(edge(band) + 1));
        let peak = (from..to).map(|i| re[i].hypot(im[i])).fold(0.0, f32::max) * 4.0 / n as f32;
        // High notes carry less energy, so they get a little help.
        let db = 20.0 * peak.max(1e-6).log10() + 1.5 * band as f32;
        ((db + 60.0) / 50.0).clamp(0.0, 1.0)
    })
}

/// Bars rise at once and fall smoothly, until they rest at zero.
pub fn fall(old: [f32; BANDS], new: [f32; BANDS]) -> [f32; BANDS] {
    std::array::from_fn(|i| {
        let level = new[i].max(old[i] * 0.8);
        if level < 0.02 { 0.0 } else { level }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lights_its_own_band() {
        for (hz, band) in [(75.0, 0), (1000.0, 6), (10_000.0, 11)] {
            let tone: Vec<f32> = (0..2048)
                .map(|i| 0.3 * (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin())
                .collect();
            let b = bands(&tone, 48_000.0);
            let loudest = (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
            assert_eq!(loudest, band, "{hz} Hz: {b:?}");
        }
    }
    #[test]
    fn silence_is_flat_and_bars_come_to_rest() {
        assert_eq!(bands(&[0.0; 2048], 48_000.0), [0.0; BANDS]);
        let mut levels = fall([0.0; BANDS], [1.0; BANDS]);
        assert_eq!(levels, [1.0; BANDS]); // up at once
        for _ in 0..30 {
            levels = fall(levels, [0.0; BANDS]);
        }
        assert_eq!(levels, [0.0; BANDS]); // so drawing stops
    }
    #[test]
    fn a_device_with_a_low_rate_does_not_break_the_bands() {
        let b = bands(&[0.1; 2048], 8_000.0);
        assert!(b.iter().all(|v| (0.0..=1.0).contains(v)), "{b:?}");
    }

    /// Not a check, a way to try the real device.
    #[test]
    #[ignore]
    fn listen() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut sound = Sound::open().unwrap();
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(30));
            println!("{:.1?}", sound.read().unwrap());
        }
    }
}
