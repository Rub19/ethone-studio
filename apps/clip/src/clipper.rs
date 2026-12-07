//! Auto-clip : les événements proches sont regroupés, et le clip part quand la série est finie.

use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Hit {
    pub game: String,
    /// Identifiant de l'événement (`games::Event::id`), pour savoir s'il est voulu.
    pub event: String,
    pub label: String,
    /// Importance, pour choisir le nom du clip : le plus fort l'emporte.
    pub weight: u8,
    /// Compte comme un kill pour nommer les séries (double, triple…).
    pub kill: bool,
    pub at: Instant,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub game: String,
    pub label: String,
    pub from: Instant,
    pub to: Instant,
    pub marks: Vec<(Instant, String)>,
}

#[derive(Default)]
pub struct Scheduler {
    hits: Vec<Hit>,
}

impl Scheduler {
    /// Ajoute un événement. Si le précédent groupe est trop loin, il est rendu pour être enregistré.
    pub fn hit(&mut self, h: Hit, merge: Duration, before: Duration, after: Duration) -> Option<Request> {
        let done = match self.hits.last() {
            Some(last) if h.at.saturating_duration_since(last.at) > merge || last.game != h.game => self.flush(before, after),
            _ => None,
        };
        self.hits.push(h);
        done
    }

    /// Le groupe en cours, si plus rien n'est arrivé depuis `after`.
    pub fn due(&mut self, now: Instant, before: Duration, after: Duration) -> Option<Request> {
        let last = self.hits.last()?;
        if now.saturating_duration_since(last.at) >= after { self.flush(before, after) } else { None }
    }

    #[cfg(test)]
    pub fn pending(&self) -> bool {
        !self.hits.is_empty()
    }

    fn flush(&mut self, before: Duration, after: Duration) -> Option<Request> {
        let hits = std::mem::take(&mut self.hits);
        let first = hits.first()?;
        let last = hits.last()?;
        let kills = hits.iter().filter(|h| h.kill).count();
        let best = hits.iter().max_by_key(|h| h.weight)?;
        let streak = crate::games::streak_label(kills, &first.game);
        // Une série de kills nommée (« Triple kill ») passe devant un simple « Kill ».
        let label = if kills >= 2 && best.weight <= 2 + kills as u8 { streak.to_string() } else { best.label.clone() };
        Some(Request {
            game: first.game.clone(),
            label,
            from: first.at.checked_sub(before).unwrap_or(first.at),
            to: last.at + after,
            marks: hits.iter().map(|h| (h.at, h.label.clone())).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kill(at: Instant) -> Hit {
        Hit { game: "valorant".into(), event: "kill".into(), label: "Kill".into(), weight: 1, kill: true, at }
    }

    #[test]
    fn merges_close_kills_into_a_streak() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut sc = Scheduler::default();
        for k in 0..3 {
            assert!(sc.hit(kill(t + s(k * 3)), s(10), s(20), s(5)).is_none());
        }
        assert!(sc.due(t + s(8), s(20), s(5)).is_none());
        let r = sc.due(t + s(11), s(20), s(5)).unwrap();
        assert_eq!(r.label, "Triple kill");
        assert_eq!(r.marks.len(), 3);
        assert_eq!(r.to, t + s(11));
        assert!(!sc.pending());
    }

    #[test]
    fn far_events_make_two_clips_and_big_labels_win() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut sc = Scheduler::default();
        sc.hit(kill(t), s(10), s(20), s(5));
        let first = sc.hit(kill(t + s(30)), s(10), s(20), s(5)).unwrap();
        assert_eq!(first.label, "Kill");
        let ace = Hit { label: "Ace".into(), event: "ace".into(), weight: 9, kill: false, ..kill(t + s(31)) };
        sc.hit(ace, s(10), s(20), s(5));
        assert_eq!(sc.due(t + s(40), s(20), s(5)).unwrap().label, "Ace");
    }
}
