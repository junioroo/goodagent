//! Debug aid: with `GOODAGENT_FRAME_STATS=1`, debug builds print every 2 seconds how many
//! frames ran, how long they took and which code lines asked for them. No chat text is printed.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use eframe::egui;

const PERIOD: Duration = Duration::from_secs(2);

pub struct FrameStats {
    enabled: bool,
    since: Instant,
    frames: u32,
    busy: Duration,
    slowest: Duration,
    causes: BTreeMap<String, u32>,
}

impl Default for FrameStats {
    fn default() -> Self {
        let on = std::env::var("GOODAGENT_FRAME_STATS").is_ok_and(|v| v == "1");
        Self {
            enabled: cfg!(debug_assertions) && on,
            since: Instant::now(),
            frames: 0,
            busy: Duration::ZERO,
            slowest: Duration::ZERO,
            causes: BTreeMap::new(),
        }
    }
}

impl FrameStats {
    /// Call at the end of each frame with the time the frame took.
    pub fn record(&mut self, ctx: &egui::Context, took: Duration) {
        if !self.enabled {
            return;
        }
        self.frames += 1;
        self.busy += took;
        self.slowest = self.slowest.max(took);
        for cause in ctx.repaint_causes() {
            *self.causes.entry(cause.to_string()).or_default() += 1;
        }
        if self.since.elapsed() >= PERIOD {
            eprintln!("{}", self.report());
            *self = Self {
                enabled: true,
                ..Self::default()
            };
        }
    }

    fn report(&self) -> String {
        let seconds = self.since.elapsed().as_secs_f32();
        let average = self.busy.as_secs_f32() * 1000.0 / self.frames.max(1) as f32;
        let mut causes: Vec<_> = self.causes.iter().collect();
        causes.sort_by(|a, b| b.1.cmp(a.1));
        let causes: Vec<String> = causes
            .iter()
            .take(5)
            .map(|(cause, count)| format!("{cause} x{count}"))
            .collect();
        format!(
            "[frames] {:.1}/s, avg {average:.1} ms, slowest {} ms; asked by: {}",
            self.frames as f32 / seconds,
            self.slowest.as_millis(),
            causes.join(", ")
        )
    }
}
