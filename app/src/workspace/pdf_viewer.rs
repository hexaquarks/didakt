use std::{
    cell::Cell,
    io,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Stylize,
    text::Line,
    widgets::{Block, Clear},
};

use super::{Focus, Workspace};
use crate::{pdf::PdfDocument, theme};

#[derive(Default)]
pub(super) struct PdfViewer {
    #[cfg(test)]
    pub(super) opened: Option<std::path::PathBuf>,
    notice: Cell<Option<(Instant, Notice)>>,
    bounds: Cell<Rect>,
    launch: Option<JoinHandle<io::Result<()>>>,
}

#[derive(Clone, Copy)]
enum Notice {
    Graphics,
    Failed,
}

impl PdfViewer {
    #[cfg(test)]
    pub(super) fn simulate_launch(&mut self, launch: JoinHandle<io::Result<()>>) {
        self.launch = Some(launch);
    }

    fn show(&self, notice: Notice) {
        self.notice
            .set(Some((Instant::now() + Duration::from_secs(8), notice)));
    }

    pub(super) fn open(&mut self, document: &PdfDocument) {
        self.dismiss();
        if self.launch.is_some() {
            return;
        }

        let path = document.path();
        if !path.is_file() || document.was_replaced() {
            self.show(Notice::Failed);
            return;
        }

        #[cfg(test)]
        {
            self.opened = Some(path.to_owned());
        }
        #[cfg(not(test))]
        {
            self.launch = Some(open::that_in_background(path));
        }
    }

    pub(super) fn poll(&mut self, now: Instant) -> bool {
        if self.launch.as_ref().is_some_and(JoinHandle::is_finished) {
            let launch = self.launch.take().expect("finished launch");
            if !matches!(launch.join(), Ok(Ok(()))) {
                self.show(Notice::Failed);
                return true;
            }
        }

        if self.notice.get().is_some_and(|(until, _)| now >= until) {
            self.dismiss();
            return true;
        }
        false
    }

    fn dismiss(&self) {
        self.notice.set(None);
        self.bounds.set(Rect::default());
    }

    pub(super) fn dismiss_visible(&self) -> bool {
        if self.bounds.get().is_empty() {
            return false;
        }
        self.dismiss();
        true
    }

    pub(super) fn dismiss_at(&self, point: Position) -> bool {
        if !self.bounds.get().contains(point) {
            return false;
        }
        self.dismiss();
        true
    }
}

impl Workspace {
    pub(super) fn draw_viewer_notice(&self, frame: &mut Frame, chat: Rect) {
        let Some(reader) = &self.reader else {
            return;
        };

        let viewer = &reader.viewer;
        viewer.bounds.set(Rect::default());
        if self.browse.is_some()
            || self.overlay_open()
            || self.tabs.menu_open()
            || self.focus.get() != Focus::Content
            || reader.document().is_none()
            || self.reader_pane.get().is_empty()
        {
            return;
        }

        let wide =
            chat.width >= 46 && chat.height >= 12 && chat.x >= self.reader_pane.get().right();
        let gap = reader.notice_space.get();
        if !wide && gap.width < 25 {
            return;
        }

        if self.graphics.borrow().requires_pdf_fallback()
            && !self.graphics_warning_shown.replace(true)
        {
            viewer.show(Notice::Graphics);
        }
        let Some((_, notice)) = viewer.notice.get() else {
            return;
        };

        let (label, detail, color) = match notice {
            Notice::Graphics => (
                "⚠ PDF graphics unavailable",
                "Open in PDF viewer for the full layout.",
                theme::ATTENTION,
            ),
            Notice::Failed => (
                "! Could not open PDF",
                "Check the PDF file and default viewer.",
                theme::ERROR,
            ),
        };
        let line = Line::raw(label).fg(color).bold();
        if !wide {
            frame.render_widget(line.centered(), gap);
            return;
        }

        let area = Rect::new(chat.right() - 45, chat.bottom() - 8, 43, 5);
        viewer.bounds.set(area);
        frame.render_widget(Clear, area);
        frame.render_widget(
            Block::bordered()
                .style(theme::text().bg(theme::HOVER_ROW))
                .border_style(theme::text().fg(theme::DIVIDER)),
            area,
        );
        frame.render_widget(line, Rect::new(area.x + 2, area.y + 1, 37, 1));
        frame.render_widget("×", Rect::new(area.right() - 3, area.y + 1, 1, 1));
        frame.render_widget(detail, Rect::new(area.x + 2, area.y + 3, 39, 1));
    }
}
