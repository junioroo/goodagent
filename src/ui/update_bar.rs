//! A bar across the top when a newer GoodAgent is on GitHub: Update installs it, then
//! Restart now opens the new version.

use std::sync::mpsc::{self, Receiver};

use anyhow::Result;
use eframe::egui::{self, RichText, ViewportCommand};

use crate::theme;
use crate::update::{self, Release};

enum State {
    Hidden,
    Checking(Receiver<Result<Option<Release>>>),
    Available(Release),
    Installing(Receiver<Result<()>>),
    Installed,
    Failed(String),
}

#[derive(Clone, Copy)]
enum Click {
    Update,
    Restart,
    Close,
}

pub struct UpdateBar {
    state: State,
    restart_on_exit: bool,
}

impl UpdateBar {
    /// Checks once per start in release builds; debug builds and tests never check.
    pub fn start() -> Self {
        let state = if cfg!(debug_assertions) {
            State::Hidden
        } else {
            update::remove_old();
            State::Checking(spawn(update::latest))
        };
        Self {
            state,
            restart_on_exit: false,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        self.poll(ctx);
        let Some((text, buttons)) = self.message() else {
            return;
        };
        let frame =
            theme::panel_frame(theme::bg(), 0.0).inner_margin(egui::Margin::symmetric(12.0, 6.0));
        let click = egui::TopBottomPanel::top("update_bar")
            .frame(frame)
            .show(ctx, |ui| bar(ui, text, buttons))
            .inner;
        if let Some(click) = click {
            self.apply(ctx, click);
        }
    }

    /// Starts the new version once the window has really closed.
    pub fn on_exit(&self) {
        if self.restart_on_exit {
            let _ = update::restart();
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let next = match &self.state {
            State::Checking(rx) => rx.try_recv().ok().map(|result| match result {
                Ok(Some(release)) => State::Available(release),
                _ => State::Hidden,
            }),
            State::Installing(rx) => rx.try_recv().ok().map(|result| match result {
                Ok(()) => State::Installed,
                Err(err) => State::Failed(format!("Update failed: {err:#}")),
            }),
            _ => None,
        };
        if let Some(next) = next {
            self.state = next;
        }
        if matches!(self.state, State::Checking(_) | State::Installing(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    fn message(&self) -> Option<(RichText, &'static [(&'static str, Click)])> {
        let text = |s: String| RichText::new(s);
        Some(match &self.state {
            State::Hidden | State::Checking(_) => return None,
            State::Available(release) => (
                text(format!(
                    "GoodAgent {} is available (you have {}).",
                    release.version,
                    update::CURRENT
                )),
                &[("Update", Click::Update), ("Later", Click::Close)],
            ),
            State::Installing(_) => (text("Downloading the update…".into()), &[]),
            State::Installed => (
                text("The update is installed. Restart GoodAgent to use it.".into()),
                &[("Restart now", Click::Restart), ("Later", Click::Close)],
            ),
            State::Failed(error) => (
                text(error.clone()).color(theme::red()),
                &[("Close", Click::Close)],
            ),
        })
    }

    fn apply(&mut self, ctx: &egui::Context, click: Click) {
        match click {
            Click::Update => {
                if let State::Available(release) = &self.state {
                    let release = release.clone();
                    self.state = State::Installing(spawn(move || update::install(&release)));
                }
            }
            Click::Restart => {
                self.restart_on_exit = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Click::Close => self.state = State::Hidden,
        }
    }
}

fn bar(ui: &mut egui::Ui, text: RichText, buttons: &[(&str, Click)]) -> Option<Click> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.label(text);
        for (label, click) in buttons {
            if ui.button(*label).clicked() {
                clicked = Some(*click);
            }
        }
    });
    clicked
}

fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_builds_and_tests_never_check_github() {
        assert!(matches!(UpdateBar::start().state, State::Hidden));
    }

    #[test]
    fn a_found_release_shows_until_dismissed() {
        let (tx, rx) = mpsc::channel();
        let mut bar = UpdateBar {
            state: State::Checking(rx),
            restart_on_exit: false,
        };
        let release = Release {
            version: "9.0.0".into(),
            archive: update_asset(),
            sums: update_asset(),
        };
        tx.send(Ok(Some(release))).unwrap();
        bar.poll(&egui::Context::default());
        assert!(bar.message().is_some());
        bar.apply(&egui::Context::default(), Click::Close);
        assert!(bar.message().is_none());
    }

    fn update_asset() -> crate::update::Asset {
        crate::update::Asset {
            name: "a".into(),
            url: "b".into(),
        }
    }
}
