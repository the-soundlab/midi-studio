//! Audioausgabe über WASAPI (cpal) auf einem wählbaren Gerät. Läuft in einem eigenen
//! Thread, öffnet das Gerät bei Fehlern oder Gerätewechsel neu.

use crate::engine::{lock, Shared};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default, Clone)]
pub struct AudioInfo {
    pub device: String,
    pub sample_rate: u32,
    pub error: Option<String>,
}

pub struct AudioCtl {
    /// Gewünschtes Gerät (None = Windows-Standard)
    pub wanted: Mutex<Option<String>>,
    pub info: Mutex<AudioInfo>,
    reopen: AtomicBool,
    /// Zusätzlicher Ausgabepuffer in Millisekunden (0 = so klein wie Windows erlaubt)
    extra_ms: AtomicU32,
}

impl AudioCtl {
    pub fn set_device(&self, dev: Option<String>) {
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = dev;
        self.reopen.store(true, Ordering::SeqCst);
    }

    /// Zusätzlichen Ausgabepuffer ändern (öffnet das Gerät neu)
    pub fn set_extra_buffer(&self, ms: u32) {
        if self.extra_ms.swap(ms.min(1000), Ordering::SeqCst) != ms.min(1000) {
            self.reopen.store(true, Ordering::SeqCst);
        }
    }

    pub fn info(&self) -> AudioInfo {
        self.info.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub fn output_devices() -> Vec<String> {
    let host = cpal::default_host();
    match host.output_devices() {
        Ok(devs) => devs.filter_map(|d| d.name().ok()).collect(),
        Err(_) => Vec::new(),
    }
}

pub fn spawn(shared: Shared, device: Option<String>, extra_ms: u32) -> Arc<AudioCtl> {
    let ctl = Arc::new(AudioCtl {
        wanted: Mutex::new(device),
        info: Mutex::new(AudioInfo::default()),
        reopen: AtomicBool::new(true),
        extra_ms: AtomicU32::new(extra_ms.min(1000)),
    });
    let c = ctl.clone();
    std::thread::Builder::new()
        .name("audio-output".into())
        .spawn(move || {
            let failed = Arc::new(AtomicBool::new(false));
            let mut current: Option<(cpal::Stream, String, bool)> = None;
            loop {
                let host = cpal::default_host();
                let wanted = c.wanted.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let default_name = host.default_output_device().and_then(|d| d.name().ok());
                let mut need = c.reopen.swap(false, Ordering::SeqCst) || failed.swap(false, Ordering::SeqCst) || current.is_none();
                // Standardgerät gewechselt?
                if let (Some((_, name, true)), Some(def)) = (&current, &default_name) {
                    if name != def {
                        need = true;
                    }
                }
                if need {
                    drop(current.take());
                    let extra = c.extra_ms.load(Ordering::SeqCst);
                    match open(&host, wanted.as_deref(), extra, shared.clone(), failed.clone()) {
                        Ok((stream, info, is_default)) => {
                            current = Some((stream, info.device.clone(), is_default));
                            *c.info.lock().unwrap_or_else(|e| e.into_inner()) = info;
                        }
                        Err(e) => {
                            c.info.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        })
        .expect("Audio-Thread konnte nicht gestartet werden");
    ctl
}

fn open(host: &cpal::Host, wanted: Option<&str>, extra_ms: u32, shared: Shared, failed: Arc<AtomicBool>) -> Result<(cpal::Stream, AudioInfo, bool), String> {
    let (device, is_default) = match wanted {
        Some(name) => match host.output_devices().ok().and_then(|mut d| d.find(|d| d.name().ok().as_deref() == Some(name))) {
            Some(d) => (d, false),
            None => (host.default_output_device().ok_or(crate::i18n::t("Kein Audioausgabegerät gefunden"))?, true),
        },
        None => (host.default_output_device().ok_or(crate::i18n::t("Kein Audioausgabegerät gefunden"))?, true),
    };
    let name = device.name().unwrap_or_else(|_| crate::i18n::t("Unbekanntes Gerät").into());
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let fmt = supported.sample_format();
    let mut config: cpal::StreamConfig = supported.into();
    // Zusätzlicher Puffer: Windows hält dann so viel Klang im Voraus (übliche 20 ms plus Zuschlag)
    if extra_ms > 0 {
        config.buffer_size = cpal::BufferSize::Fixed(config.sample_rate.0 * (20 + extra_ms) / 1000);
    }
    lock(&shared).set_sample_rate(config.sample_rate.0 as f32);
    let stream = match fmt {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, shared, failed),
        cpal::SampleFormat::I16 => build::<i16>(&device, &config, shared, failed),
        cpal::SampleFormat::I32 => build::<i32>(&device, &config, shared, failed),
        cpal::SampleFormat::U16 => build::<u16>(&device, &config, shared, failed),
        other => return Err(tf!("Nicht unterstütztes Sampleformat: {}", format!("{other:?}"))),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((
        stream,
        AudioInfo { device: name, sample_rate: config.sample_rate.0, error: None },
        is_default,
    ))
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, shared: Shared, failed: Arc<AtomicBool>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut l: Vec<f32> = Vec::new();
    let mut r: Vec<f32> = Vec::new();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let frames = data.len() / channels.max(1);
                if l.len() < frames {
                    l.resize(frames, 0.0);
                    r.resize(frames, 0.0);
                }
                lock(&shared).render(&mut l[..frames], &mut r[..frames]);
                for (i, frame) in data.chunks_mut(channels).enumerate() {
                    match frame.len() {
                        0 => {}
                        1 => frame[0] = T::from_sample((l[i] + r[i]) * 0.5),
                        _ => {
                            frame[0] = T::from_sample(l[i]);
                            frame[1] = T::from_sample(r[i]);
                            for s in &mut frame[2..] {
                                *s = T::from_sample(0.0f32);
                            }
                        }
                    }
                }
            },
            move |_err| failed.store(true, Ordering::SeqCst),
            None,
        )
        .map_err(|e| e.to_string())
}
