//! Son du jeu (WASAPI en boucle sur la sortie par défaut) et micro, gardés en mémoire.

use crate::ring::PcmRing;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Ring = Arc<Mutex<PcmRing>>;

pub struct Capture {
    _streams: Vec<cpal::Stream>,
    pub game: Option<Ring>,
    pub mic: Option<Ring>,
    pub errors: Vec<String>,
}

pub fn start(keep: Duration, game: bool, mic: bool) -> Capture {
    let host = cpal::default_host();
    let mut c = Capture { _streams: Vec::new(), game: None, mic: None, errors: Vec::new() };
    if game {
        // Sur WASAPI, un flux d'entrée ouvert sur une sortie enregistre ce qu'elle joue.
        match host.default_output_device().ok_or("aucune sortie audio".to_string()).and_then(|d| {
            let cfg = d.default_output_config().map_err(|e| e.to_string())?;
            open(&d, cfg, keep)
        }) {
            Ok((s, r)) => {
                c._streams.push(s);
                c.game = Some(r);
            }
            Err(e) => c.errors.push(format!("son du jeu : {e}")),
        }
    }
    if mic {
        match host.default_input_device().ok_or("aucun micro".to_string()).and_then(|d| {
            let cfg = d.default_input_config().map_err(|e| e.to_string())?;
            open(&d, cfg, keep)
        }) {
            Ok((s, r)) => {
                c._streams.push(s);
                c.mic = Some(r);
            }
            Err(e) => c.errors.push(format!("micro : {e}")),
        }
    }
    c
}

fn open(dev: &cpal::Device, cfg: cpal::SupportedStreamConfig, keep: Duration) -> Result<(cpal::Stream, Ring), String> {
    let ring = Arc::new(Mutex::new(PcmRing::new(cfg.sample_rate(), cfg.channels(), keep + Duration::from_secs(5))));
    let r = ring.clone();
    let stream = dev
        .build_input_stream::<f32, _, _>(
            cfg.config(),
            move |data: &[f32], _| {
                if let Ok(mut g) = r.lock() {
                    g.push(data, Instant::now());
                }
            },
            |e| eprintln!("audio : {e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, ring))
}
