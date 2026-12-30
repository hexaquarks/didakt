use std::{
    borrow::Cow,
    cell::OnceCell,
    env,
    io::{self, IsTerminal, Write},
    num::NonZeroU32,
    process::{Command, Stdio},
    sync::LazyLock,
    task::Poll,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use image::{DynamicImage, Rgb, RgbImage, imageops};
use kitty_graphics_protocol::{
    Action, Command as GraphicsCommand, Compression, DeleteTarget, ESC, ImageFormat,
    TransmissionMedium,
};
use ratatui::crossterm::{
    Command as TerminalCommand, SynchronizedUpdate,
    style::Colored,
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Rect, Size},
    widgets::Widget,
};
#[cfg(unix)]
use ratatui_image::picker::cap_parser::Response;
use ratatui_image::{
    FontSize, Image,
    picker::{
        Capability, Picker, ProtocolType,
        cap_parser::{Parser, QueryStdioOptions},
    },
    protocol::{Protocol, halfblocks::Halfblocks, kitty::Kitty},
    sliced::{SlicedImage, SlicedProtocol},
};

use super::{
    herdr::HerdrPage,
    layout::{ColumnCrop, MAX_FIT_WIDTH_PIXELS, PageSlice},
    raster::MAX_READER_EDGE_PIXELS,
};

const CAPABILITY_QUERY_TIMEOUT_MS: i32 = 500;
// Kitty's quiet mode suppresses replies so cleanup cannot inject terminal input.
pub(super) const NO_PROTOCOL_REPLIES: u8 = 2;
const HALF_BLOCKS_PER_CELL: u16 = 2;
const HALFBLOCK_SOURCE_EDGE_PIXELS: u32 = 1600;
const MAX_INLINE_UPLOAD_EDGE_PIXELS: u32 = 1600;
// The Triangle filter stores a floating-point RGBA intermediate. Limit that
// scratch space to 16 MiB for small adjustments to a cached reader page.
const MAX_RESIZE_SCRATCH_PIXELS: u64 = 1024 * 1024;
const DEFAULT_CELL_SIZE: FontSize = FontSize::new(10, 20);
pub(crate) const KITTY_PLACEHOLDER: char = '\u{10eeee}';
const TMUX_PASSTHROUGH: &str = "allow-passthrough";
// Tmux reports discarded output on a 100 ms timer. Wait for it to account
// for the loss and have a chance to resume forwarding before replaying.
const TMUX_UPLOAD_CHECK_INTERVAL: Duration = Duration::from_millis(150);
// A busy tmux client can still have the file command in its output queue.
// Replacing it with a full inline page there stalls the following scroll frames.
const SCROLL_FILE_GRACE: Duration = Duration::from_millis(300);
const TMUX_UPLOAD_RECOVERY_WINDOW: Duration = Duration::from_secs(3);
const MAX_TMUX_UPLOAD_REPLAYS: u8 = 3;

// The coordinate marks and explicit Kitty placeholders follow Texo's retained_image.rs.
static KITTY_COORDINATES: LazyLock<Vec<char>> = LazyLock::new(|| {
    include_str!("kitty_diacritics.txt")
        .trim_end()
        .chars()
        .collect()
});

pub(super) fn coordinate_limit() -> u16 {
    KITTY_COORDINATES.len() as u16
}

#[cfg(unix)]
const PROBE_READ_BYTES: usize = 256;

#[derive(Clone)]
pub(super) struct KittyTerminal {
    pub(super) cell: FontSize,
    pub(super) tmux: bool,
    pub(super) compress: bool,
    pub(super) recovery_client: Option<TmuxGraphicsClient>,
}

#[derive(Clone)]
pub(super) enum GraphicsBackend {
    Kitty(KittyTerminal),
    Herdr(KittyTerminal),
    Fixed(Picker),
    Halfblocks { cell: FontSize, color: bool },
}

impl GraphicsBackend {
    pub(super) fn detect() -> (Self, Option<TmuxPassthrough>) {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return (Self::fallback(), None);
        }

        let options = QueryStdioOptions {
            timeout_ms: CAPABILITY_QUERY_TIMEOUT_MS,
            kitty_compression: true,
            ..QueryStdioOptions::default()
        };

        query_terminal(options).unwrap_or_else(|| (Self::fallback(), None))
    }

    // In-memory workspaces have no terminal. Only detection should consult NO_COLOR.
    pub(super) fn unprobed() -> Self {
        Self::Halfblocks {
            cell: DEFAULT_CELL_SIZE,
            color: true,
        }
    }

    fn fallback() -> Self {
        // Picker::halfblocks also invokes tmux capability detection, which sets
        // the pane's allow-passthrough option as a side effect.
        Self::halfblocks(DEFAULT_CELL_SIZE)
    }

    pub(super) fn halfblocks(cell: FontSize) -> Self {
        Self::Halfblocks {
            cell,
            color: !Colored::ansi_color_disabled_memoized(),
        }
    }

    pub(super) fn cell(&self) -> FontSize {
        match self {
            Self::Kitty(terminal) | Self::Herdr(terminal) => terminal.cell,
            Self::Fixed(picker) => picker.font_size(),
            Self::Halfblocks { cell, .. } => *cell,
        }
    }

    pub(super) fn reader_bounds(&self, cells: Size) -> (u32, u32) {
        if matches!(self, Self::Halfblocks { .. }) {
            // Text cells have a fixed number of samples regardless of display density.
            return (HALFBLOCK_SOURCE_EDGE_PIXELS, HALFBLOCK_SOURCE_EDGE_PIXELS);
        }

        bitmap_bounds(cells, self.cell(), MAX_READER_EDGE_PIXELS)
    }

    pub(super) fn inline_bounds(&self, cells: Size) -> (u32, u32) {
        bitmap_bounds(cells, self.cell(), MAX_INLINE_UPLOAD_EDGE_PIXELS)
    }

    pub(super) fn prepare_thumbnail(
        &self,
        raster: &DynamicImage,
        cells: Size,
        reader_page: bool,
    ) -> io::Result<(PreparedPage, Option<PreparedPage>)> {
        let bounds = self.inline_bounds(cells);
        if let Self::Kitty(terminal) = self {
            // Dim the fitted bitmap, including any padding in the last cell.
            let image = fit_bitmap(raster, cells, terminal.cell, bounds, None);
            let dimmed = dim_bitmap(image.clone());

            let inline = terminal.inline_thumbnail();
            let page = if reader_page && terminal.supports_local_files() {
                terminal.prepare_staged_page(image, cells)?
            } else {
                inline.prepare_page(image, cells)?
            };
            let backdrop = inline.prepare_page(dimmed, cells)?;
            return Ok((page, Some(backdrop)));
        }

        // Sixel covers must fit the cell grid at native resolution. Keep oversized previews bounded.
        if let Self::Fixed(picker) = self {
            let cell = picker.font_size();
            let width = u32::from(cells.width) * u32::from(cell.width);
            let height = u32::from(cells.height) * u32::from(cell.height);
            if width.max(height) > MAX_INLINE_UPLOAD_EDGE_PIXELS {
                return Self::halfblocks(cell).prepare_thumbnail(raster, cells, reader_page);
            }
        }

        let page = self.prepare_region(raster, cells, None, bounds)?;
        Ok((page, None))
    }

    pub(super) fn prepare_backdrop(
        &self,
        raster: &DynamicImage,
        cells: Size,
    ) -> io::Result<PreparedPage> {
        let image = fit_bitmap(raster, cells, self.cell(), self.reader_bounds(cells), None);
        let dimmed = dim_bitmap(image);

        match self {
            Self::Kitty(terminal) => terminal.prepare_page(dimmed, cells),
            Self::Herdr(terminal) => {
                let fallback = prepare_halfblocks(raster, cells, terminal.cell)?;
                let image = HerdrPage::new(dimmed, terminal.compress)?;
                Ok(PreparedPage::Herdr { image, fallback })
            }
            _ => unreachable!("only Kitty terminals retain backdrop uploads"),
        }
    }

    pub(super) fn prepare_reader_page(
        &self,
        raster: &DynamicImage,
        cells: Size,
        crop: Option<ColumnCrop>,
        bounds: (u32, u32),
    ) -> io::Result<PreparedPage> {
        if let Self::Kitty(terminal) = self {
            let image = fit_bitmap(raster, cells, terminal.cell, bounds, None);
            return terminal.prepare_staged_page(image, cells);
        }

        self.prepare_region(raster, cells, crop, bounds)
    }

    pub(super) fn prepare_region(
        &self,
        raster: &DynamicImage,
        cells: Size,
        crop: Option<ColumnCrop>,
        bounds: (u32, u32),
    ) -> io::Result<PreparedPage> {
        let font = self.cell();
        match self {
            Self::Herdr(terminal) => {
                let image = fit_bitmap(raster, cells, font, bounds, None);
                let fallback = prepare_halfblocks(raster, cells, font)?;
                let image = HerdrPage::new(image, terminal.compress)?;

                Ok(PreparedPage::Herdr { image, fallback })
            }
            Self::Kitty(terminal) => {
                // Kitty scales the upload to the cell grid and addresses each visible cell.
                let image = fit_bitmap(raster, cells, font, bounds, None);
                terminal.prepare_page(image, cells)
            }
            Self::Halfblocks { color: false, .. } => {
                let image = fit_bitmap(raster, cells, font, monochrome_bounds(cells), None);
                Ok(PreparedPage::Halfblocks(encode_monochrome(image, cells)))
            }
            Self::Halfblocks { color: true, .. } => {
                prepare_halfblocks(raster, cells, font).map(PreparedPage::Halfblocks)
            }
            Self::Fixed(picker) => {
                let (image, visible_cells) = fit_fixed_page(raster, cells, font, crop);
                PreparedPage::fixed(picker, image, visible_cells)
            }
        }
    }
}

fn fit_fixed_page(
    raster: &DynamicImage,
    cells: Size,
    font: FontSize,
    crop: Option<ColumnCrop>,
) -> (DynamicImage, Size) {
    let columns = crop.map_or(cells.width, |crop| crop.width);
    let visible_cells = Size::new(columns, cells.height);
    let bounds = (
        u32::from(columns) * u32::from(font.width),
        u32::from(cells.height) * u32::from(font.height),
    );

    (fit_bitmap(raster, cells, font, bounds, crop), visible_cells)
}

// Fit the same viewport as the unobscured page before cutting out rectangles.
// Resampling individual strips would shift fine strokes along dialog edges.
pub(super) fn draw_fixed_regions(
    frame: &mut Frame,
    picker: &Picker,
    raster: &DynamicImage,
    slice: PageSlice,
    area: Rect,
    regions: &[Rect],
    dimmed: bool,
) {
    let font = picker.font_size();
    let key = slice.prepared_key;
    let (page, _) = fit_fixed_page(raster, key.cells, font, key.crop);

    for &region in regions {
        let left = slice.left + (region.x - area.x);
        let top = slice.skip + (region.y - area.y);
        let visible = page.crop_imm(
            u32::from(left) * u32::from(font.width),
            u32::from(top) * u32::from(font.height),
            u32::from(region.width) * u32::from(font.width),
            u32::from(region.height) * u32::from(font.height),
        );

        let pixels = if dimmed { dim_bitmap(visible) } else { visible };
        if let Ok(protocol) = picker.new_protocol(pixels, region.as_size(), Default::default()) {
            frame.render_widget(Image::new(&protocol), region);
        }
    }
}

pub(super) fn dim_bitmap(image: DynamicImage) -> DynamicImage {
    let mut pixels = image.into_rgb8();
    for channel in pixels.as_mut() {
        *channel /= crate::theme::BACKDROP_CHANNEL_DIVISOR;
    }

    pixels.into()
}

fn halfblock_bounds(cells: Size) -> (u32, u32) {
    let height = u32::from(cells.height) * u32::from(HALF_BLOCKS_PER_CELL);
    (u32::from(cells.width), height)
}

fn prepare_halfblocks(raster: &DynamicImage, cells: Size, font: FontSize) -> io::Result<Buffer> {
    let image = fit_bitmap(raster, cells, font, halfblock_bounds(cells), None);

    encode_halfblocks(image, cells)
}

fn native_image_fallback(image: &DynamicImage, cells: Size) -> io::Result<Buffer> {
    // The native bitmap already includes the viewport crop and page padding.
    if Colored::ansi_color_disabled_memoized() {
        let (width, height) = monochrome_bounds(cells);
        let reduced = image.resize_exact(width, height, imageops::FilterType::Triangle);
        return Ok(encode_monochrome(reduced, cells));
    }

    let (width, height) = halfblock_bounds(cells);
    let reduced = image.resize_exact(width, height, imageops::FilterType::Triangle);

    encode_halfblocks(reduced, cells)
}

fn encode_halfblocks(image: DynamicImage, cells: Size) -> io::Result<Buffer> {
    let encoded = Halfblocks::new(image, cells).map_err(io::Error::other)?;
    let area = Rect::from((Default::default(), cells));
    let mut buffer = Buffer::empty(area);
    Image::new(&Protocol::Halfblocks(encoded)).render(area, &mut buffer);

    Ok(buffer)
}

fn monochrome_bounds(cells: Size) -> (u32, u32) {
    (u32::from(cells.width) * 2, u32::from(cells.height) * 2)
}

fn encode_monochrome(image: DynamicImage, cells: Size) -> Buffer {
    // Without foreground/background colors, equal half blocks would be invisible.
    // Use one bit per quadrant, in reading order from the upper left.
    const QUADRANTS: [char; 16] = [
        ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
    ];

    let area = Rect::from((Default::default(), cells));
    let mut buffer = Buffer::empty(area);
    if area.is_empty() {
        return buffer;
    }

    let mut pixels = image.into_luma8();
    imageops::dither(&mut pixels, &imageops::BiLevel);
    let bit = |x, y| usize::from(pixels[(x, y)][0] != 0);

    for row in 0..cells.height {
        let y = u32::from(row) * 2;
        for column in 0..cells.width {
            let x = u32::from(column) * 2;
            let upper = bit(x, y) | (bit(x + 1, y) << 1);
            let lower = bit(x, y + 1) | (bit(x + 1, y + 1) << 1);

            buffer[(column, row)].set_char(QUADRANTS[upper | (lower << 2)]);
        }
    }

    buffer
}

// Scale both edges together so capped uploads still cover the same cell grid.
fn bitmap_bounds(cells: Size, pixels_per_cell: FontSize, max_edge: u32) -> (u32, u32) {
    let width = u32::from(cells.width) * u32::from(pixels_per_cell.width);
    let height = u32::from(cells.height) * u32::from(pixels_per_cell.height);
    let longest = width.max(height);

    if longest <= max_edge {
        return (width, height);
    }

    let ratio = f64::from(max_edge) / f64::from(longest);
    let scaled = |edge| (f64::from(edge) * ratio).round().max(1.0) as u32;
    (scaled(width), scaled(height))
}

pub(super) fn content_height(
    raster: &DynamicImage,
    cells: Size,
    font: FontSize,
    height: u32,
) -> u32 {
    let terminal_width = f64::from(cells.width) * f64::from(font.width);
    let terminal_height = terminal_width * f64::from(raster.height()) / f64::from(raster.width());
    let image_rows = terminal_height / f64::from(font.height);
    let image_height = (image_rows * f64::from(height) / f64::from(cells.height)).round() as u32;

    image_height.clamp(1, height)
}

pub(super) fn fit_bitmap(
    raster: &DynamicImage,
    cells: Size,
    font: FontSize,
    (width, height): (u32, u32),
    crop: Option<ColumnCrop>,
) -> DynamicImage {
    let image_height = content_height(raster, cells, font, height);

    // Crop fixed protocols from the cached source before resampling. Both
    // edges use the full page grid so adjacent crops agree on the source pixels.
    let cropped = crop.map(|crop| {
        let source_x = |column| u32::from(column) * raster.width() / u32::from(cells.width);
        let left = source_x(crop.left);
        let right = source_x(crop.left + crop.width);
        raster.crop_imm(left, 0, (right - left).max(1), raster.height())
    });

    let source = cropped.as_ref().unwrap_or(raster);
    let scratch_pixels = u64::from(source.width()) * u64::from(image_height);

    // Bilinear sampling covers a 2x2 neighborhood. Keep the wider Triangle
    // filter for larger reductions, including thumbnails and half blocks.
    if let Some(rgb) = source.as_rgb8()
        && scratch_pixels > MAX_RESIZE_SCRATCH_PIXELS
        && width * 2 > source.width()
        && image_height * 2 > source.height()
    {
        return fit_reader_pixels(rgb, width, height, image_height);
    }

    let resized = source.resize_exact(width, image_height, imageops::FilterType::Triangle);
    if image_height == height {
        return resized;
    }

    // Preserve the aspect ratio when the last cell is only partially covered.
    let mut aligned = RgbImage::from_pixel(width, height, Rgb([255; 3]));
    imageops::replace(&mut aligned, &resized.into_rgb8(), 0, 0);

    DynamicImage::ImageRgb8(aligned)
}

fn fit_reader_pixels(image: &RgbImage, width: u32, height: u32, image_height: u32) -> DynamicImage {
    let mut aligned = RgbImage::new(width, height);
    let content_bytes = width as usize * image_height as usize * 3;
    aligned.as_mut()[content_bytes..].fill(255);

    if image.dimensions() == (width, image_height) {
        aligned.as_mut()[..content_bytes].copy_from_slice(&image.as_raw()[..content_bytes]);
        return DynamicImage::ImageRgb8(aligned);
    }

    // Sample pixel centers directly into the page, leaving its bottom padding white.
    for (y, row) in aligned.rows_mut().take(image_height as usize).enumerate() {
        let v = (y as f32 + 0.5) / image_height as f32;

        for (x, pixel) in row.enumerate() {
            let u = (x as f32 + 0.5) / width as f32;
            *pixel = imageops::sample_bilinear(image, u, v).expect("pixel center inside page");
        }
    }

    DynamicImage::ImageRgb8(aligned)
}

pub(super) enum PreparedPage {
    Kitty {
        protocol: SlicedProtocol,
        fallback: Buffer,
        id: NonZeroU32,
        uploaded: bool,
        recovery: Option<Box<UploadRecovery>>,
    },
    Herdr {
        image: HerdrPage,
        fallback: Buffer,
    },
    Halfblocks(Buffer),
    Fixed {
        protocol: SlicedProtocol,
        fallback: Buffer,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UploadCheck {
    Waiting,
    Replayed,
    Settled,
    Failed,
}

impl PreparedPage {
    pub(super) fn fixed(picker: &Picker, image: DynamicImage, size: Size) -> io::Result<Self> {
        let fallback = native_image_fallback(&image, size)?;
        let protocol = SlicedProtocol::new(picker, image, Some(size)).map_err(io::Error::other)?;

        Ok(Self::Fixed { protocol, fallback })
    }

    pub(super) fn needs_staged_upload(&self) -> bool {
        matches!(
            self,
            Self::Kitty {
                uploaded: false,
                recovery: Some(_),
                ..
            }
        )
    }

    pub(super) fn advance_staged_upload(
        &mut self,
        writer: &mut impl Write,
        now: Instant,
        scrolling: bool,
    ) -> io::Result<UploadCheck> {
        let Self::Kitty {
            protocol,
            uploaded,
            recovery,
            ..
        } = self
        else {
            return Ok(UploadCheck::Settled);
        };
        let Some(watch) = recovery.as_mut() else {
            return Ok(UploadCheck::Settled);
        };
        if *uploaded {
            return watch.check_upload(writer, now, scrolling, &OnceCell::new());
        }

        let Poll::Ready(viewer) = watch.poll_viewer(scrolling) else {
            return Ok(UploadCheck::Waiting);
        };
        let Some(viewer) = viewer else {
            // The original viewer is gone. Leave the first upload to the
            // regular draw path for configurations without discard reporting.
            *recovery = None;
            return Ok(UploadCheck::Settled);
        };

        // Ratatui-image exposes the transfer as a prefix on the first cell.
        // Render that cell off-screen so the current viewport can stay visible.
        let area = Rect::new(0, 0, 1, 1);
        let mut buffer = Buffer::empty(area);
        SlicedImage::new(protocol, (0, 0).into()).render(area, &mut buffer);
        let symbol = buffer[area.as_position()].symbol();
        let (sequence, _) = symbol
            .split_once(KITTY_PLACEHOLDER)
            .expect("Kitty upload precedes the first placeholder");

        // A file command is self-contained. Only reset the decoder before
        // an inline upload, and never on the strength of a cached preflight.
        if watch.local.is_none() && watch.can_reset_decoder(&viewer) {
            finish_incomplete_upload(writer)?;
        }
        let sequence = batch_tmux_upload(sequence, watch.client.input_limit);
        // Keep the inline sequence for recovery if the client misses the file.
        let upload = watch
            .local
            .as_ref()
            .map_or(sequence.as_ref(), |file| &file.sequence);
        writer.write_all(upload.as_bytes())?;
        writer.flush()?;
        watch.watch_transfer(&sequence, viewer.discarded);
        *uploaded = true;
        Ok(UploadCheck::Waiting)
    }

    pub(super) fn draw(&mut self, frame: &mut Frame, area: Rect, skip: u16, left: u16) {
        self.draw_slice(frame, area, skip, left, false, &OnceCell::new());
    }

    pub(super) fn draw_slice(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        skip: u16,
        left: u16,
        behind_dialog: bool,
        viewer_cache: &OnceCell<Option<GhosttyViewer>>,
    ) {
        if area.is_empty() {
            return;
        }

        match self {
            Self::Herdr { .. } | Self::Halfblocks(_) => {
                self.draw_cell_raster(frame, area, skip, left);
            }
            // Fixed image rows cannot be cropped horizontally by the terminal.
            Self::Fixed { .. } if left > 0 => {
                self.draw_cell_raster(frame, area, skip, left);
            }
            Self::Fixed {
                protocol: SlicedProtocol::Sliced(rows),
                ..
            } => {
                // Each iTerm2 row has its own image. Limit the count after skipping
                // so a scrolled page cannot paint past the bottom of the pane.
                for (row_area, image) in area.rows().zip(rows.iter().skip(usize::from(skip))) {
                    frame.render_widget(Image::new(image), row_area);
                }
            }
            Self::Fixed { protocol, .. } | Self::Kitty { protocol, .. } => {
                let image = SlicedImage::new(protocol, (0, -(skip as i16)).into());
                frame.render_widget(image, area);
                if let Self::Kitty {
                    uploaded, recovery, ..
                } = self
                {
                    add_kitty_coordinates(
                        frame,
                        area,
                        skip,
                        left,
                        recovery.as_deref_mut(),
                        behind_dialog,
                        viewer_cache,
                    );
                    *uploaded = true;
                }
            }
        }
    }

    pub(super) fn uploaded_id(&self) -> Option<NonZeroU32> {
        match self {
            Self::Kitty {
                id, uploaded: true, ..
            } => Some(*id),
            Self::Herdr { image, .. } => image.uploaded_id(),
            _ => None,
        }
    }

    // Match the temporary native placement when a dialog exposes the cell raster.
    pub(super) fn draw_zoom_preview(&self, frame: &mut Frame, area: Rect, slice: PageSlice) {
        let fallback = self.fallback();

        let source = slice.prepared_key.cells;
        let target = slice.key.cells;
        let source_column =
            |column| (u32::from(column) * u32::from(source.width) / u32::from(target.width)) as u16;

        let buffer = frame.buffer_mut();
        for row in 0..area.height {
            let y = slice.source_row(slice.skip + row, u32::from(source.height)) as u16;
            let y = y.min(source.height - 1);

            for column in 0..area.width {
                let x = source_column(slice.left + column);
                buffer[(area.x + column, area.y + row)] = fallback[(x, y)].clone();
            }
        }
    }

    fn fallback(&self) -> &Buffer {
        match self {
            Self::Kitty { fallback, .. }
            | Self::Herdr { fallback, .. }
            | Self::Fixed { fallback, .. }
            | Self::Halfblocks(fallback) => fallback,
        }
    }

    pub(super) fn draw_cell_raster(&self, frame: &mut Frame, area: Rect, skip: u16, left: u16) {
        let cells = self.fallback();
        let buffer = frame.buffer_mut();
        for row in 0..area.height {
            for column in 0..area.width {
                buffer[(area.x + column, area.y + row)] =
                    cells[(left + column, skip + row)].clone();
            }
        }
    }

    pub(super) fn check_upload(
        &mut self,
        writer: &mut impl Write,
        now: Instant,
        viewer_cache: &OnceCell<Option<GhosttyViewer>>,
    ) -> io::Result<UploadCheck> {
        match self {
            Self::Kitty {
                recovery: Some(recovery),
                ..
            } => recovery.check_upload(writer, now, false, viewer_cache),
            _ => Ok(UploadCheck::Settled),
        }
    }
}

fn add_kitty_coordinates(
    frame: &mut Frame,
    area: Rect,
    skip: u16,
    left: u16,
    recovery: Option<&mut UploadRecovery>,
    behind_dialog: bool,
    viewer_cache: &OnceCell<Option<GhosttyViewer>>,
) {
    let buffer = frame.buffer_mut();
    let first = &buffer[area.as_position()];
    let Some((upload, identity)) = first.symbol().split_once(KITTY_PLACEHOLDER) else {
        return;
    };
    let Some(image_mark) = identity.chars().nth(2) else {
        return;
    };

    // Only a confirmed Ghostty viewer gets implicit columns. It reads each row's
    // origin and infers the rest, so scrolling changes just one cell per row.
    // A dialog interrupts the row, so its right side needs explicit columns.
    let implicit_columns = recovery.is_some() && !behind_dialog;
    let mut sequence = Cow::Borrowed(upload);
    if !upload.is_empty()
        && let Some(recovery) = recovery
    {
        sequence = batch_tmux_upload(upload, recovery.client.input_limit);
        recovery.watch_upload(&sequence, viewer_cache);
    }

    // Preserve the upload before the first placeholder even when panning
    // replaces that cell with a different source column.
    let mut symbol = String::new();
    if left > 0 {
        symbol.push_str(&sequence);
    } else if let Cow::Owned(mut combined) = sequence {
        combined.push(KITTY_PLACEHOLDER);
        combined.push_str(identity);
        buffer[area.as_position()].set_symbol(&combined);
    }

    if implicit_columns && left == 0 {
        return;
    }

    // At the left edge the library already wrote column zero on each row.
    let first_column = if left == 0 { 1 } else { 0 };
    let columns = if implicit_columns { 1 } else { area.width };

    for row in 0..area.height {
        let row_mark = KITTY_COORDINATES[usize::from(skip + row)];

        for column in first_column..columns {
            let column_mark = KITTY_COORDINATES[usize::from(left + column)];
            symbol.extend([KITTY_PLACEHOLDER, row_mark, column_mark, image_mark]);
            buffer[(area.x + column, area.y + row)].set_symbol(&symbol);
            symbol.clear();
        }
    }
}

impl KittyTerminal {
    // A separate virtual placement leaves the original upload at its native scale.
    // Kitty identifies the placement by the placeholder's underline color.
    pub(super) fn draw_scaled(
        &self,
        frame: &mut Frame,
        area: Rect,
        slice: PageSlice,
        id: NonZeroU32,
    ) {
        use ratatui::{buffer::CellDiffOption, style::Color};
        use std::num::NonZeroU16;

        let size = slice.key.cells;
        let placement = format!(
            "\x1b_Ga=p,U=1,q=2,i={id},p=1,c={},r={};\x1b\\",
            size.width, size.height
        );
        let mut symbol = wrap_passthrough(&placement, self.tmux);
        let [high, r, g, b] = id.get().to_be_bytes();
        let image_mark = KITTY_COORDINATES[usize::from(high)];
        let buffer = frame.buffer_mut();

        for row in 0..area.height {
            let row_mark = KITTY_COORDINATES[usize::from(slice.skip + row)];
            for column in 0..area.width {
                let column_mark = KITTY_COORDINATES[usize::from(slice.left + column)];
                symbol.extend([KITTY_PLACEHOLDER, row_mark, column_mark, image_mark]);
                let cell = &mut buffer[(area.x + column, area.y + row)];
                cell.set_symbol(&symbol)
                    .set_fg(Color::Rgb(r, g, b))
                    .set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
                cell.underline_color = Color::Rgb(0, 0, 1);
                symbol.clear();
            }
        }
    }

    pub(super) fn prepare_page(
        &self,
        image: DynamicImage,
        cells: Size,
    ) -> io::Result<PreparedPage> {
        self.prepare_upload(image, cells, None)
    }

    pub(super) fn inline_thumbnail(&self) -> Self {
        Self {
            recovery_client: None,
            ..self.clone()
        }
    }

    pub(super) fn supports_local_files(&self) -> bool {
        self.recovery_client
            .as_ref()
            .is_some_and(|client| client.local_files)
    }

    fn prepare_staged_page(&self, image: DynamicImage, cells: Size) -> io::Result<PreparedPage> {
        let file = image
            .as_rgb8()
            .filter(|_| self.supports_local_files())
            .and_then(|rgb| write_page_file(rgb.as_raw()).ok());

        self.prepare_upload(image, cells, file)
    }

    fn prepare_upload(
        &self,
        image: DynamicImage,
        cells: Size,
        local: Option<tempfile::TempPath>,
    ) -> io::Result<PreparedPage> {
        let fallback = native_image_fallback(&image, cells)?;
        let id = rand::random::<NonZeroU32>();
        let mut recovery = self.recovery_client.clone().map(UploadRecovery::new);
        if let (Some(watch), Some(path)) = (&mut recovery, local) {
            watch.local = LocalUpload::page(path, &image, cells, id);
        }

        let kitty = Kitty::new(image, cells, id.get(), self.tmux, self.compress, false)
            .map_err(io::Error::other)?;

        Ok(PreparedPage::Kitty {
            protocol: SlicedProtocol::Kitty(kitty),
            fallback,
            id,
            uploaded: false,
            recovery: recovery.map(Box::new),
        })
    }

    pub(super) fn delete(&self, writer: &mut impl Write, id: NonZeroU32) -> io::Result<()> {
        let command = GraphicsCommand::builder()
            .action(Action::Delete)
            .image_id(id.get())
            .delete_target(DeleteTarget::ById { free_data: true })
            .quiet(NO_PROTOCOL_REPLIES)
            .build();

        let sequence = command.serialize(&[]).map_err(io::Error::other)?;
        writer.write_all(wrap_passthrough(&sequence, self.tmux).as_bytes())
    }
}

pub(crate) fn sync_frame<W: Write>(
    writer: &mut W,
    passthrough: bool,
    draw: impl FnOnce(&mut W) -> io::Result<()>,
) -> io::Result<()> {
    if !passthrough {
        return writer.sync_update(draw)?;
    }

    // Keep the normal Crossterm ordering, including ending a failed draw.
    write_tmux_command(writer, BeginSynchronizedUpdate)?;
    let result = draw(writer);
    write_tmux_command(writer, EndSynchronizedUpdate)?;
    writer.flush()?;

    result
}

fn write_tmux_command(writer: &mut impl Write, command: impl TerminalCommand) -> io::Result<()> {
    let mut sequence = String::new();
    command
        .write_ansi(&mut sequence)
        .map_err(io::Error::other)?;

    writer.write_all(wrap_passthrough(&sequence, true).as_bytes())
}

// Each passthrough makes tmux reset and restore terminal modes, including
// mouse reporting. Keep Kitty's chunk boundaries, but forward a page in one
// envelope when it fits the server's control sequence buffer.
fn batch_tmux_upload(sequence: &str, input_limit: usize) -> Cow<'_, str> {
    const BOUNDARY: &str = "\x1b\\\x1bPtmux;";
    if sequence.len() >= input_limit || !sequence.contains(BOUNDARY) {
        return Cow::Borrowed(sequence);
    }

    Cow::Owned(sequence.replace(BOUNDARY, ""))
}

fn wrap_passthrough(sequence: &str, tmux: bool) -> String {
    let (start, escape, end) = Parser::tmux_start_escape_end(tmux);

    format!("{start}{}{end}", sequence.replace(char::from(ESC), escape))
}

fn query_terminal(
    options: QueryStdioOptions,
) -> Option<(GraphicsBackend, Option<TmuxPassthrough>)> {
    let terminal_program = env::var("TERM_PROGRAM").unwrap_or_default();
    let in_herdr = terminal_program == "herdr";
    let in_tmux = !in_herdr
        && (terminal_program == "tmux"
            || env::var("TERM").is_ok_and(|term| term.starts_with("tmux"))
            || env::var_os("TMUX_PANE").is_some());

    if in_herdr || in_tmux {
        if Colored::ansi_color_disabled_memoized() {
            return None;
        }

        return detect_multiplexer(in_tmux, options);
    }

    Some((query_direct_terminal(options, &terminal_program)?, None))
}

fn query_direct_terminal(options: QueryStdioOptions, program: &str) -> Option<GraphicsBackend> {
    let konsole = env::var_os("KONSOLE_VERSION").is_some_and(|value| !value.is_empty());
    if konsole {
        // The picker skips both Kitty and device attributes on Konsole. Ask for
        // device attributes alongside its cell-size query, without using placeholders.
        let mut output = io::stdout().lock();
        output.write_all(b"\x1b[c").ok()?;
        output.flush().ok()?;
    }

    let picker = Picker::from_query_stdio_with_options(options).ok()?;
    let cell = picker.font_size();
    if !valid_cell_size(cell) {
        return None;
    }

    // VS Code sets TERM_PROGRAM even when its image addon is disabled.
    if program == "vscode" && picker.protocol_type() == ProtocolType::Iterm2 {
        return Some(GraphicsBackend::halfblocks(cell));
    }

    if picker.protocol_type() == ProtocolType::Kitty {
        // The foreground color is part of the Kitty image identity.
        if Colored::ansi_color_disabled_memoized() {
            return Some(GraphicsBackend::halfblocks(cell));
        }

        return Some(GraphicsBackend::Kitty(KittyTerminal {
            cell,
            tmux: false,
            recovery_client: None,
            compress: picker
                .capabilities()
                .contains(&Capability::KittyCompression),
        }));
    }

    if picker.protocol_type() == ProtocolType::Halfblocks {
        Some(GraphicsBackend::halfblocks(cell))
    } else {
        Some(GraphicsBackend::Fixed(picker))
    }
}

fn detect_multiplexer(
    in_tmux: bool,
    options: QueryStdioOptions,
) -> Option<(GraphicsBackend, Option<TmuxPassthrough>)> {
    // These terminals can upload images but do not support Kitty placeholders.
    let incomplete_kitty_support = ["WEZTERM_EXECUTABLE", "KONSOLE_VERSION"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()));
    if incomplete_kitty_support {
        return None;
    }

    let (pane, passthrough) = if in_tmux {
        let pane = TmuxPane::current()?;
        let passthrough = pane.prepare_graphics()?;

        (Some(pane), passthrough)
    } else {
        (None, None)
    };

    // A tmux client can be on a different host. Test a disposable pixel before
    // sending any page by file, then restrict that path to a single Ghostty viewer.
    let probe = (cfg!(unix) && in_tmux).then(LocalUpload::probe).flatten();
    let mut terminal = query_multiplexer(in_tmux, options, probe.as_ref())
        .filter(|terminal| valid_cell_size(terminal.cell))?;
    let local_files = terminal.compress && probe.is_some_and(|file| file.consumed());

    // The client can arrive while tmux starts the app and runs the probe.
    terminal.recovery_client = pane.and_then(|pane| pane.graphics_client(local_files));

    let backend = if in_tmux {
        GraphicsBackend::Kitty(terminal)
    } else {
        GraphicsBackend::Herdr(terminal)
    };

    Some((backend, passthrough))
}

fn valid_cell_size(cell: FontSize) -> bool {
    cell.width > 0
        && cell.height > 0
        && u32::from(cell.width.max(cell.height)) <= MAX_FIT_WIDTH_PIXELS
}

#[cfg(not(unix))]
fn query_multiplexer(
    _: bool,
    _: QueryStdioOptions,
    _: Option<&LocalUpload>,
) -> Option<KittyTerminal> {
    None
}

#[cfg(unix)]
fn query_multiplexer(
    tmux: bool,
    options: QueryStdioOptions,
    probe: Option<&LocalUpload>,
) -> Option<KittyTerminal> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let timeout = Duration::from_millis(options.timeout_ms.try_into().ok()?);
    let query = Parser::query(tmux, options);
    {
        let mut output = io::stdout().lock();
        if let Some(file) = probe {
            output.write_all(file.sequence.as_bytes()).ok()?;
        }
        output.write_all(query.as_bytes()).ok()?;
        output.flush().ok()?;
    }

    // Ratatui has already entered raw mode. Read replies before returning to key events.
    let input = io::stdin();
    let mut descriptors = [PollFd::new(&input, PollFlags::IN)];
    let mut parser = Parser::new();
    let mut buffer = [0; PROBE_READ_BYTES];
    let mut supports_kitty = false;
    let mut cell_size = None;
    let mut compress = false;
    let mut finished = false;
    let deadline = Instant::now() + timeout;

    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let wait = Timespec::try_from(remaining).ok()?;
        if poll(&mut descriptors, Some(&wait)).ok()? == 0 {
            return None;
        }

        if !descriptors[0].revents().contains(PollFlags::IN) {
            return None;
        }

        let count = rustix::io::read(&input, &mut buffer[..]).ok()?;
        if count == 0 {
            return None;
        }

        for byte in &buffer[..count] {
            for response in parser.push(char::from(*byte)) {
                match response {
                    Response::Kitty => supports_kitty = true,
                    Response::KittyCompression => compress = true,
                    Response::CellSize(Some((width, height))) => {
                        cell_size = Some(FontSize::new(width, height));
                    }
                    Response::Status => finished = true,
                    _ => {}
                }
            }
        }

        if finished && supports_kitty {
            // Herdr can advertise Kitty before an attached client supplies pixel dimensions.
            let cell = cell_size
                .or_else(window_cell_size)
                .or((!tmux).then_some(DEFAULT_CELL_SIZE))?;

            return Some(KittyTerminal {
                cell,
                tmux,
                compress,
                recovery_client: None,
            });
        }
    }

    None
}

#[cfg(unix)]
fn window_cell_size() -> Option<FontSize> {
    let window = crossterm::terminal::window_size().ok()?;
    let width = window.width.checked_div(window.columns)?;
    let height = window.height.checked_div(window.rows)?;

    let cell = FontSize::new(width, height);
    valid_cell_size(cell).then_some(cell)
}

#[derive(Clone)]
struct TmuxPane {
    socket: String,
    id: String,
}

impl TmuxPane {
    fn current() -> Option<Self> {
        let id = env::var("TMUX_PANE").ok()?;
        let pane_number = id.strip_prefix('%')?;
        pane_number.parse::<u32>().ok()?;

        let session = env::var("TMUX").ok()?;

        // TMUX ends with the server PID and session index. The preceding socket
        // path selects the invoking pane's server even without a control tty.
        let socket = session.rsplitn(3, ',').nth(2)?.to_owned();
        Some(Self { socket, id })
    }

    fn prepare_graphics(&self) -> Option<Option<TmuxPassthrough>> {
        if self.option("-Apv")?.trim() == "all" {
            return Some(None);
        }

        if !self.option("-pv")?.trim().is_empty() || !self.has_ghostty_client()? {
            return None;
        }

        // "on" can drop uploads during a tmux redraw. -o installs "all" only
        // while the pane still has no explicit option of its own.
        self.run(&["set-option", "-po", "-t", &self.id, TMUX_PASSTHROUGH, "all"])?;

        Some(Some(TmuxPassthrough(self.clone())))
    }

    fn has_ghostty_client(&self) -> Option<bool> {
        let window = self.run(&["display-message", "-p", "-t", &self.id, "#{window_id}"])?;
        let clients = self.run(&["list-clients", "-F", "#{window_id} #{client_termname}"])?;
        let matching_client = format!("{} xterm-ghostty", window.trim());

        Some(clients.lines().any(|client| client == matching_client))
    }

    fn graphics_client(&self, local_files: bool) -> Option<TmuxGraphicsClient> {
        let viewer = self.sole_ghostty_viewer()?;
        if viewer.split && !local_files {
            return None;
        }

        let input_limit = self
            .run(&["show-options", "-sv", "input-buffer-size"])
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or_default();

        Some(TmuxGraphicsClient {
            pane: self.clone(),
            pid: viewer.pid,
            input_limit,
            local_files,
        })
    }

    fn sole_ghostty_viewer(&self) -> Option<GhosttyViewer> {
        let output = self.run(&[
            "display-message",
            "-p",
            "-t",
            &self.id,
            "#{window_id} #{window_panes}",
            ";",
            "list-clients",
            "-F",
            "#{window_id} #{client_termname} #{client_pid} #{client_discarded}",
        ])?;
        let (window_info, clients) = output.split_once('\n')?;
        let (window, pane_count) = window_info.split_once(' ')?;
        let mut viewers = clients.lines().filter_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.next() == Some(window)).then_some(fields)
        });
        let mut viewer = viewers.next()?;
        if viewers.next().is_some() || viewer.next() != Some("xterm-ghostty") {
            return None;
        }

        let pid = viewer.next()?.parse().ok()?;
        let discarded = viewer.next()?.parse().ok()?;
        Some(GhosttyViewer {
            pid,
            discarded,
            split: pane_count != "1",
        })
    }

    fn option(&self, flags: &str) -> Option<String> {
        self.run(&["show-options", flags, "-t", &self.id, TMUX_PASSTHROUGH])
    }

    fn run(&self, arguments: &[&str]) -> Option<String> {
        let output = Command::new("tmux")
            .args(["-S", &self.socket])
            .args(arguments)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }

        String::from_utf8(output.stdout).ok()
    }
}

#[derive(Clone, Copy)]
pub(super) struct GhosttyViewer {
    pid: u32,
    discarded: u64,
    split: bool,
}

#[derive(Clone)]
pub(super) struct TmuxGraphicsClient {
    pane: TmuxPane,
    pid: u32,
    input_limit: usize,
    local_files: bool,
}

impl TmuxGraphicsClient {
    fn viewer(&self) -> Option<GhosttyViewer> {
        let viewer = self.pane.sole_ghostty_viewer()?;
        (viewer.pid == self.pid && (!viewer.split || self.local_files)).then_some(viewer)
    }
}

// The Kitty temporary-file medium lets a local viewer read a page without
// blocking the stream carrying scroll updates. The worker writes the pixels.
// TempPath also removes a page cancelled before the terminal reads it.
fn write_page_file(rgb: &[u8]) -> io::Result<tempfile::TempPath> {
    // Ghostty accepts /tmp even when the app and client have different
    // per-process temporary directories (e.g. a detached server on macOS).
    let file = tempfile::Builder::new()
        .prefix("tty-graphics-protocol-")
        .tempfile_in("/tmp")?;
    let mut encoder = flate2::write::ZlibEncoder::new(file, flate2::Compression::fast());
    encoder.write_all(rgb)?;

    Ok(encoder.finish()?.into_temp_path())
}

struct LocalUpload {
    path: tempfile::TempPath,
    sequence: String,
}

impl LocalUpload {
    fn probe() -> Option<Self> {
        let path = write_page_file(&[0, 0, 0]).ok()?;
        let command = GraphicsCommand::builder()
            .action(Action::Query)
            .image_id(34)
            .dimensions(1, 1);

        Self::new(path, command)
    }

    fn page(
        path: tempfile::TempPath,
        image: &DynamicImage,
        cells: Size,
        id: NonZeroU32,
    ) -> Option<Self> {
        let command = GraphicsCommand::builder()
            .action(Action::TransmitAndDisplay)
            .image_id(id.get())
            .dimensions(image.width(), image.height())
            .display_area(u32::from(cells.width), u32::from(cells.height))
            .unicode_placeholder(cells.width, cells.height);

        Self::new(path, command)
    }

    fn new(
        path: tempfile::TempPath,
        command: kitty_graphics_protocol::CommandBuilder,
    ) -> Option<Self> {
        let command = command
            .medium(TransmissionMedium::TempFile)
            .format(ImageFormat::Rgb)
            .compression(Compression::Zlib)
            .quiet(NO_PROTOCOL_REPLIES)
            .path(path.to_str()?)
            .build();
        let sequence = wrap_passthrough(&command.serialize_with_path().ok()?, true);

        Some(Self { path, sequence })
    }

    fn consumed(&self) -> bool {
        matches!(self.path.try_exists(), Ok(false))
    }
}

pub(super) struct UploadRecovery {
    client: TmuxGraphicsClient,
    local: Option<LocalUpload>,
    pending: Option<PendingUpload>,
    probe: Option<JoinHandle<(Instant, Option<GhosttyViewer>)>>,
}

struct PendingUpload {
    sequence: String,
    discarded: u64,
    check_at: Instant,
    expires_at: Instant,
    remaining: u8,
    waiting_for_quiet: bool,
}

impl UploadRecovery {
    fn new(client: TmuxGraphicsClient) -> Self {
        Self {
            client,
            local: None,
            pending: None,
            probe: None,
        }
    }

    // Querying the tmux server can take several frames. Only the counter
    // read runs in the background. The renderer still owns every PTY write.
    fn poll_viewer(&mut self, scrolling: bool) -> Poll<Option<GhosttyViewer>> {
        if self
            .probe
            .as_ref()
            .is_some_and(|probe| !probe.is_finished())
        {
            return Poll::Pending;
        }

        if let Some(probe) = self.probe.take()
            && let Ok((finished, viewer)) = probe.join()
            && finished.elapsed() < TMUX_UPLOAD_CHECK_INTERVAL
        {
            return Poll::Ready(viewer);
        }

        if !scrolling {
            return Poll::Ready(self.client.viewer());
        }

        let client = self.client.clone();
        let probe = thread::Builder::new()
            .name("tmux-upload-check".into())
            .spawn(move || {
                let viewer = client.viewer();
                (Instant::now(), viewer)
            });
        match probe {
            Ok(probe) => {
                self.probe = Some(probe);
                Poll::Pending
            }
            Err(_) => Poll::Ready(self.client.viewer()),
        }
    }

    fn finish_probe(&mut self) {
        if let Some(probe) = self.probe.take() {
            let _ = probe.join();
        }
    }

    fn can_reset_decoder(&self, viewer: &GhosttyViewer) -> bool {
        // A new split shares the decoder and may have its own upload in
        // progress. Recheck the live pane layout before sending a bare tail.
        !viewer.split && self.client.viewer().is_some_and(|current| !current.split)
    }

    fn watch_upload(&mut self, sequence: &str, viewer_cache: &OnceCell<Option<GhosttyViewer>>) {
        // An immediate page turn can supersede a speculative preflight.
        self.local = None;
        self.finish_probe();
        if let Some(viewer) = *viewer_cache.get_or_init(|| self.client.viewer())
            && !viewer.split
        {
            self.watch_transfer(sequence, viewer.discarded);
        }
    }

    fn watch_transfer(&mut self, sequence: &str, discarded: u64) {
        let now = Instant::now();
        self.pending = Some(PendingUpload {
            sequence: sequence.to_owned(),
            discarded,
            check_at: now + TMUX_UPLOAD_CHECK_INTERVAL,
            expires_at: now + TMUX_UPLOAD_RECOVERY_WINDOW,
            remaining: MAX_TMUX_UPLOAD_REPLAYS,
            waiting_for_quiet: false,
        });
    }

    fn check_upload(
        &mut self,
        writer: &mut impl Write,
        now: Instant,
        scrolling: bool,
        viewer_cache: &OnceCell<Option<GhosttyViewer>>,
    ) -> io::Result<UploadCheck> {
        let Some(pending) = &mut self.pending else {
            return Ok(UploadCheck::Settled);
        };
        if self.local.as_ref().is_some_and(LocalUpload::consumed) {
            self.local = None;
            self.pending = None;
            return Ok(UploadCheck::Settled);
        }
        if now < pending.check_at {
            return Ok(UploadCheck::Waiting);
        }

        // A dialog may have covered the page for the entire recovery
        // window. An unread file still needs its first inline transfer,
        // even if the viewer no longer reports a discard counter.
        if self.local.is_some() {
            if scrolling && now < pending.check_at + SCROLL_FILE_GRACE {
                return Ok(UploadCheck::Waiting);
            }

            writer.write_all(pending.sequence.as_bytes())?;
            self.local = None;
            pending.expires_at = now + TMUX_UPLOAD_RECOVERY_WINDOW;
            pending.record_replay();
            return Ok(UploadCheck::Replayed);
        }

        let viewer = if scrolling {
            let Poll::Ready(viewer) = self.poll_viewer(true) else {
                return Ok(UploadCheck::Waiting);
            };
            viewer
        } else {
            *viewer_cache.get_or_init(|| self.client.viewer())
        };

        let mut pending = self.pending.take().unwrap();
        let Some(viewer) = viewer else {
            return Ok(UploadCheck::Failed);
        };
        let discarded = viewer.discarded;
        if discarded == pending.discarded && !pending.waiting_for_quiet {
            return Ok(UploadCheck::Settled);
        }
        if now >= pending.expires_at || pending.remaining == 0 {
            return Ok(UploadCheck::Failed);
        }

        if discarded != pending.discarded {
            // Sending another large upload while tmux is still discarding
            // output makes it take longer for the client to catch up.
            pending.discarded = discarded;
            pending.waiting_for_quiet = true;
            pending.check_at = now + TMUX_UPLOAD_CHECK_INTERVAL;
            self.pending = Some(pending);
            return Ok(UploadCheck::Waiting);
        }

        let reset = self.can_reset_decoder(&viewer);
        if reset {
            finish_incomplete_upload(writer)?;
        }
        writer.write_all(pending.sequence.as_bytes())?;
        if reset {
            // The discarded output can include the end of the original frame.
            // Release Ghostty even if the reader gets no further input.
            write_tmux_command(writer, EndSynchronizedUpdate)?;
        }

        pending.record_replay();
        self.pending = Some(pending);

        Ok(UploadCheck::Replayed)
    }
}

impl PendingUpload {
    fn record_replay(&mut self) {
        self.remaining -= 1;
        self.waiting_for_quiet = false;
        self.check_at = Instant::now() + TMUX_UPLOAD_CHECK_INTERVAL;
    }
}

impl Drop for UploadRecovery {
    fn drop(&mut self) {
        self.finish_probe();
    }
}

fn finish_incomplete_upload(writer: &mut impl Write) -> io::Result<()> {
    // Ghostty treats new transmissions as continuations until it receives a
    // final chunk. Tmux may have lost that chunk along with the page.
    let sequence = GraphicsCommand::builder()
        .more_data(false)
        .quiet(NO_PROTOCOL_REPLIES)
        .build()
        .serialize(&[])
        .map_err(io::Error::other)?;

    writer.write_all(wrap_passthrough(&sequence, true).as_bytes())
}

// Keep passthrough available until both the reader and the previews have sent
// their final image deletions. Dropping a failed probe also restores inheritance.
pub(super) struct TmuxPassthrough(TmuxPane);

impl Drop for TmuxPassthrough {
    fn drop(&mut self) {
        let pane = &self.0;
        let still_enabled = format!("#{{==:#{{{TMUX_PASSTHROUGH}}},all}}");
        let inherit = format!("set-option -pu -t {} {TMUX_PASSTHROUGH}", pane.id);

        // Check and restore in the same tmux command queue so a newer "off"
        // or "on" override survives the reader's cleanup.
        let _ = pane.run(&["if-shell", "-F", "-t", &pane.id, &still_enabled, &inherit]);
    }
}

#[cfg(test)]
impl TmuxGraphicsClient {
    pub(super) fn disconnected(socket: &std::path::Path, local_files: bool) -> Self {
        Self {
            pane: TmuxPane {
                socket: socket.to_string_lossy().into_owned(),
                id: "%0".into(),
            },
            pid: std::process::id(),
            input_limit: 0,
            local_files,
        }
    }
}

#[cfg(test)]
impl PreparedPage {
    pub(super) fn simulate_pending_transfer(&mut self) {
        let Self::Kitty {
            recovery: Some(recovery),
            uploaded,
            ..
        } = self
        else {
            panic!("expected a recoverable tmux upload");
        };

        *uploaded = true;
        recovery.watch_transfer("pending upload", 0);
        recovery.pending.as_mut().unwrap().check_at = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use image::{GrayImage, Luma, Rgb, RgbImage};
    use ratatui::{layout::Size, style::Color};

    use super::{batch_tmux_upload, encode_monochrome, fit_reader_pixels, wrap_passthrough};

    #[cfg(unix)]
    #[test]
    fn direct_terminal_uses_reported_graphics_over_program_hints() {
        use std::{env, fs::File, io::Write, process::Command, thread};

        use nix::sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr};

        use super::{GraphicsBackend, ProtocolType, QueryStdioOptions, query_terminal};

        const EXPECTED: &str = "DIDAKT_TEST_DIRECT_BACKEND";
        if let Ok(expected) = env::var(EXPECTED) {
            let (backend, _) = query_terminal(QueryStdioOptions::default()).unwrap();
            match backend {
                GraphicsBackend::Fixed(picker) => {
                    assert_eq!(expected, "sixel");
                    assert_eq!(picker.protocol_type(), ProtocolType::Sixel);
                }
                GraphicsBackend::Halfblocks { cell, .. } => {
                    assert_eq!(expected, "text");
                    assert_eq!((cell.width, cell.height), (8, 17));
                }
                _ => panic!("unexpected direct graphics backend"),
            }
            return;
        }

        // Isolate terminal environment variables and stdin from parallel tests.
        for (program, attributes, expected) in [
            ("konsole", "?62;1;4", "sixel"),
            ("vscode", "?1;2", "text"),
            ("vscode", "?62;4;9;22", "sixel"),
        ] {
            let pty = nix::pty::openpty(None, None).unwrap();
            let mut mode = tcgetattr(&pty.slave).unwrap();
            cfmakeraw(&mut mode);
            tcsetattr(&pty.slave, SetArg::TCSANOW, &mode).unwrap();

            let mut master = File::from(pty.master);
            write!(master, "\x1b[{attributes}c\x1b[6;17;8t\x1b[0n").unwrap();

            let mut child = Command::new(env::current_exe().unwrap());
            child
                .args(["--exact", thread::current().name().unwrap()])
                .stdin(pty.slave)
                .env(EXPECTED, expected)
                .env("TERM", "xterm-256color")
                .env("TERM_PROGRAM", program)
                .env_remove("TMUX")
                .env_remove("TMUX_PANE")
                .env_remove("WEZTERM_EXECUTABLE")
                .env_remove("KONSOLE_VERSION");
            if program == "konsole" {
                child.env("KONSOLE_VERSION", "251203");
            }

            let output = child.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{program}: {stdout}"
            );
            assert!(
                stdout.contains("\x1b[c"),
                "{program} did not request device attributes"
            );
        }
    }

    #[test]
    fn unprobed_renderer_keeps_color_until_terminal_detection() {
        use super::{DEFAULT_CELL_SIZE, GraphicsBackend};

        assert!(matches!(
            GraphicsBackend::unprobed(),
            GraphicsBackend::Halfblocks { color: true, .. }
        ));

        let detected = GraphicsBackend::halfblocks(DEFAULT_CELL_SIZE);
        let color_enabled = !crossterm::style::Colored::ansi_color_disabled_memoized();
        assert!(
            matches!(detected, GraphicsBackend::Halfblocks { color, .. } if color == color_enabled)
        );
    }

    #[test]
    fn monochrome_preview_fits_the_page_to_the_requested_grid() {
        use super::{GraphicsBackend, PreparedPage};

        let backend = GraphicsBackend::Halfblocks {
            cell: (8, 16).into(),
            color: false,
        };
        let page = GrayImage::from_fn(80, 80, |x, _| Luma([if x < 40 { 0 } else { 255 }]));
        let size = Size::new(10, 5);
        let prepared = backend
            .prepare_reader_page(&page.into(), size, None, (80, 80))
            .unwrap();
        let PreparedPage::Halfblocks(buffer) = prepared else {
            panic!("expected a monochrome preview");
        };

        assert_eq!(buffer.area.as_size(), size);
        assert_eq!(buffer[(0, 2)].symbol(), " ");
        assert_eq!(buffer[(9, 2)].symbol(), "█");
    }

    #[test]
    fn monochrome_cells_keep_ink_on_both_axes_without_color_attributes() {
        let pixels = GrayImage::from_fn(4, 4, |x, y| {
            let white = match (x / 2, y / 2) {
                (0, 0) => x == 0,
                (1, 0) => y == 1,
                (0, 1) => x == y - 2,
                _ => true,
            };
            Luma([if white { 255 } else { 0 }])
        });

        let cells = encode_monochrome(pixels.into(), Size::new(2, 2));

        assert_eq!(cells[(0, 0)].symbol(), "▌");
        assert_eq!(cells[(1, 0)].symbol(), "▄");
        assert_eq!(cells[(0, 1)].symbol(), "▚");
        assert_eq!(cells[(1, 1)].symbol(), "█");
        for cell in cells.content {
            assert_eq!(cell.fg, Color::Reset);
            assert_eq!(cell.bg, Color::Reset);
        }
    }

    #[cfg(unix)]
    #[test]
    fn queued_file_can_arrive_during_scroll_without_an_inline_replay() {
        use super::{
            LocalUpload, SCROLL_FILE_GRACE, TmuxGraphicsClient, UploadCheck, UploadRecovery,
        };
        use std::cell::OnceCell;

        let directory = tempfile::tempdir().unwrap();
        let client = TmuxGraphicsClient::disconnected(directory.path(), true);
        let mut recovery = UploadRecovery::new(client);
        let mut output = Vec::new();
        let viewer = OnceCell::new();

        for consumed in [true, false] {
            recovery.local = Some(LocalUpload::probe().unwrap());
            recovery.watch_transfer("inline", 0);
            let due = recovery.pending.as_ref().unwrap().check_at;
            let check = recovery
                .check_upload(&mut output, due, true, &viewer)
                .unwrap();
            assert_eq!(check, UploadCheck::Waiting);
            assert!(output.is_empty());

            if consumed {
                std::fs::remove_file(&recovery.local.as_ref().unwrap().path).unwrap();
            }

            let deadline = due + SCROLL_FILE_GRACE;
            let check = recovery
                .check_upload(&mut output, deadline, true, &viewer)
                .unwrap();
            if consumed {
                assert_eq!(check, UploadCheck::Settled);
                assert!(output.is_empty());
            } else {
                assert_eq!(check, UploadCheck::Replayed);
                assert_eq!(output, b"inline");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_reader_thumbnails_stage_files_and_cancellation_removes_them() {
        use super::{
            DEFAULT_CELL_SIZE, GraphicsBackend, KittyTerminal, PreparedPage, TmuxGraphicsClient,
        };
        use image::DynamicImage;
        use ratatui::layout::Size;

        let directory = tempfile::tempdir().unwrap();
        let client = TmuxGraphicsClient::disconnected(directory.path(), true);
        let backend = GraphicsBackend::Kitty(KittyTerminal {
            cell: DEFAULT_CELL_SIZE,
            tmux: true,
            compress: true,
            recovery_client: Some(client),
        });
        let raster = DynamicImage::new_rgb8(60, 80);
        let cells = Size::new(6, 4);
        let (saved, _) = backend.prepare_thumbnail(&raster, cells, false).unwrap();
        assert!(!saved.needs_staged_upload());

        let (reader, backdrop) = backend.prepare_thumbnail(&raster, cells, true).unwrap();
        assert!(!backdrop.unwrap().needs_staged_upload());
        let PreparedPage::Kitty {
            recovery: Some(watch),
            ..
        } = &reader
        else {
            panic!("reader thumbnail should have a recoverable upload");
        };
        let path = watch.local.as_ref().unwrap().path.to_path_buf();
        assert!(path.exists());

        drop(reader);
        assert!(!path.exists());
    }

    #[test]
    fn batching_respects_the_tmux_limit_and_preserves_each_kitty_command() {
        let first = "\x1b_Gq=2,m=1;AAAA\x1b\\";
        let last = "\x1b_Gm=0;BBBB\x1b\\";
        let split = wrap_passthrough(first, true) + &wrap_passthrough(last, true);
        let combined = wrap_passthrough(&format!("{first}{last}"), true);

        assert_eq!(batch_tmux_upload(&split, 0), split);
        assert_eq!(batch_tmux_upload(&split, split.len()), split);
        assert_eq!(batch_tmux_upload(&split, 1024), combined);
        assert_eq!(batch_tmux_upload(&combined, 1024), combined);
    }

    #[test]
    fn fitting_a_cached_page_preserves_pixel_centers_and_bottom_padding() {
        let source = RgbImage::from_fn(4, 4, |x, y| Rgb([60 * x as u8, 60 * y as u8, 0]));

        let exact = fit_reader_pixels(&source, 4, 4, 4);
        assert_eq!(exact.as_rgb8(), Some(&source));

        let padded = fit_reader_pixels(&source, 4, 5, 4).into_rgb8();
        assert!(padded.as_raw().starts_with(source.as_raw()));
        assert!(
            padded
                .rows()
                .next_back()
                .unwrap()
                .all(|pixel| *pixel == Rgb([255; 3]))
        );

        let smaller = fit_reader_pixels(&source, 3, 4, 3).into_rgb8();
        assert_eq!(smaller.dimensions(), (3, 4));
        assert_eq!(smaller[(1, 1)], Rgb([90, 90, 0]));
        assert_eq!(smaller[(1, 3)], Rgb([255; 3]));
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tmux_tests;
