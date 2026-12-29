//! How far an update's download is, for its popup (`ask::updates`) and for
//! Settings. A new release is offered by the update card
//! (`src/update_card/`); in the popup only where that can't open.

use super::super::App;
use super::El;
use crate::theme::{fill, Colors};
use iced::{
    widget::{container, row, Space},
    Length,
};

impl App {
    /// How much of the update is downloaded, 0 to 1, while it downloads and
    /// its size is known.
    pub(in crate::app) fn downloaded(&self) -> Option<f32> {
        let stage = self.update_stage.load(std::sync::atomic::Ordering::Relaxed);
        let (here, all) = *self.update_got.lock().unwrap_or_else(|e| e.into_inner());
        (stage == sauron::updates::DOWNLOADING && all > 0)
            .then(|| (here as f64 / all as f64).min(1.) as f32)
    }

    /// The download's line filling up, or that something goes on.
    pub(super) fn install_bar<'a>(&self, k: Colors) -> El<'a> {
        let Some(part) = self.downloaded() else {
            return self.working_bar(k);
        };
        let done = (part * 1000.) as u16;
        let line = container(Space::new().width(Length::Fill).height(4))
            .width(Length::FillPortion(done.max(1)))
            .style(fill(k.accent, 2.));
        let rest = Space::new()
            .width(Length::FillPortion((1000 - done).max(1)))
            .height(4);
        container(row![line, rest])
            .style(fill(k.separator, 2.))
            .into()
    }
}
