//! D'où viennent les événements : API officielles (LoL, CS2, Dota 2, Rocket League) ou l'écran.
//! Aucun détecteur ne lit ni n'écrit dans la mémoire d'un jeu.

pub mod gsi;
pub mod lol;
pub mod ocr;
pub mod rl;
pub mod screen;

use crate::clipper::Hit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Instant;

/// Arrête le détecteur quand il est lâché.
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn new() -> (Self, Arc<AtomicBool>) {
        let f = Arc::new(AtomicBool::new(false));
        (Self(f.clone()), f)
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub fn hit(game: &str, event: &str, label: impl Into<String>, weight: u8, kill: bool) -> Hit {
    Hit { game: game.into(), event: event.into(), label: label.into(), weight, kill, at: Instant::now() }
}

pub type Out = Sender<Hit>;
