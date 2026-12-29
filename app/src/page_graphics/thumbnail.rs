use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    num::{NonZeroU32, NonZeroUsize},
    ops::Range,
    path::Path,
    sync::atomic::AtomicBool,
    time::Instant,
};

use image::{DynamicImage, ImageFormat, ImageReader, Limits, Pixel};
use ratatui_image::picker::ProtocolType;
use tempfile::NamedTempFile;

use ratatui::{
    Frame,
    buffer::Cell,
    layout::{Rect, Size},
};

use super::{
    raster,
    terminal::{GraphicsBackend, PreparedPage, UploadCheck, coordinate_limit},
    worker::PageSource,
};

use crate::pdf::CachedPdfRevision;

const PDF_THUMBNAIL_EDGE_PIXELS: u32 = 480;

#[derive(Clone)]
pub(crate) struct ThumbnailRenderer(GraphicsBackend);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) struct PdfRevision(CachedPdfRevision);

impl PdfRevision {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        return Self::from_file(&crate::pdf::open_pdf_file(path)?);

        #[cfg(not(windows))]
        CachedPdfRevision::from_metadata(&crate::pdf::regular_file_metadata(path)?).map(Self)
    }

    fn from_file(file: &fs::File) -> io::Result<Self> {
        CachedPdfRevision::from_file(file).map(Self)
    }

    pub(crate) fn open(self, pdf: &Path) -> io::Result<fs::File> {
        let file = crate::pdf::open_pdf_file(pdf)?;
        self.check_revision(Self::from_file(&file)?)?;

        Ok(file)
    }

    fn check(self, pdf: &Path) -> io::Result<()> {
        self.check_revision(Self::read(pdf)?)
    }

    fn check_revision(self, current: Self) -> io::Result<()> {
        if current != self {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PDF changed during thumbnail rendering",
            ));
        }

        Ok(())
    }
}

impl Default for ThumbnailRenderer {
    fn default() -> Self {
        Self(GraphicsBackend::unprobed())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum IconDimming {
    Darken,
    Fade,
}

impl IconDimming {
    fn apply(self, pixel: &mut image::Rgba<u8>) {
        use crate::theme::BACKDROP_CHANNEL_DIVISOR;

        match self {
            Self::Darken => pixel.apply_without_alpha(|channel| channel / BACKDROP_CHANNEL_DIVISOR),
            // The host background stays unchanged. Darkening would increase contrast on light terminals.
            Self::Fade => pixel[3] /= BACKDROP_CHANNEL_DIVISOR,
        }
    }
}

impl ThumbnailRenderer {
    pub(super) fn new(backend: &GraphicsBackend) -> Self {
        match backend {
            GraphicsBackend::Kitty(terminal) | GraphicsBackend::Herdr(terminal) => {
                Self(GraphicsBackend::Kitty(terminal.clone()))
            }
            GraphicsBackend::Halfblocks { .. } => Self(backend.clone()),
            GraphicsBackend::Fixed(picker) if picker.protocol_type() == ProtocolType::Sixel => {
                Self(backend.clone())
            }
            GraphicsBackend::Fixed(picker) => Self(GraphicsBackend::halfblocks(picker.font_size())),
        }
    }

    pub(crate) fn uses_sixel(&self) -> bool {
        matches!(self.0, GraphicsBackend::Fixed(_))
    }

    // The icon needs transparency over both normal and selected rows. PDF fitting
    // pads partial cells with white, so prepare the square artwork directly.
    pub(crate) fn missing_pdf_icon(&self, rows: u16, available_columns: u16) -> Option<Thumbnail> {
        self.square_icon(rows, available_columns, IconDimming::Darken, |edge| {
            let icon = image::load_from_memory(include_bytes!("file-off.png")).ok()?;
            Some(icon.resize(edge, edge, image::imageops::FilterType::Triangle))
        })
    }

    pub(crate) fn square_icon(
        &self,
        rows: u16,
        available_columns: u16,
        dimming: IconDimming,
        render: impl FnOnce(u32) -> Option<DynamicImage>,
    ) -> Option<Thumbnail> {
        self.inline_icon(rows, available_columns, 1.0, dimming, render)
    }

    pub(crate) fn inline_icon(
        &self,
        rows: u16,
        available_columns: u16,
        aspect: f64,
        dimming: IconDimming,
        render: impl FnOnce(u32) -> Option<DynamicImage>,
    ) -> Option<Thumbnail> {
        if matches!(self.0, GraphicsBackend::Halfblocks { .. }) {
            return None;
        }

        let cell = self.0.cell();
        let native_height = u32::from(rows) * u32::from(cell.height);
        let width = (f64::from(native_height) * aspect).round() as u32;
        let cell_width = NonZeroU32::new(u32::from(cell.width))?;
        let columns = u16::try_from(width.div_ceil(cell_width.get())).ok()?;
        if columns == 0 || columns > available_columns {
            return None;
        }

        // Pad partial cells and keep the margins equal without stretching the icon.
        let columns = columns + (available_columns - columns) % 2;
        if columns.max(rows) > coordinate_limit() {
            return None;
        }

        // Size the placement at native density. Only the uploaded pixels need a bound.
        let size = Size::new(columns, rows);
        let (canvas_width, height) = self.0.inline_bounds(size);

        // Rounding a scaled height up can make a wide wordmark exceed its canvas.
        let height = if width > canvas_width {
            height.min((f64::from(canvas_width) / aspect) as u32)
        } else {
            height
        };

        let icon = render(height)?;
        let mut image = DynamicImage::new_rgba8(canvas_width, height);
        let left = canvas_width.checked_sub(icon.width())? / 2;
        image::imageops::replace(&mut image, &icon, i64::from(left), 0);

        let rows_per_column = f64::from(cell.width) / f64::from(cell.height);
        if let GraphicsBackend::Fixed(picker) = &self.0 {
            return Some(Thumbnail {
                page: PreparedPage::fixed(picker, image, size).ok()?,
                backdrop: None,
                size,
                rows_per_column,
            });
        }

        let GraphicsBackend::Kitty(terminal) = &self.0 else {
            return None;
        };
        let terminal = terminal.inline_thumbnail();
        let mut dimmed = image.to_rgba8();
        for pixel in dimmed.pixels_mut() {
            dimming.apply(pixel);
        }

        Some(Thumbnail {
            page: terminal.prepare_page(image, size).ok()?,
            backdrop: Some(terminal.prepare_page(dimmed.into(), size).ok()?),
            size,
            rows_per_column,
        })
    }

    pub(crate) fn render_sizes(
        &self,
        pdf: &Path,
        cached: Option<(&Path, PdfRevision)>,
        sizes: impl IntoIterator<Item = Size>,
        cancelled: &AtomicBool,
    ) -> io::Result<Vec<Thumbnail>> {
        let raster = match cached {
            Some((image, revision)) => cached_raster(pdf, image, revision, cancelled)?,
            None => first_page(pdf, cancelled)?,
        };

        let mut thumbnails: Vec<Thumbnail> = Vec::new();
        for bounds in sizes {
            raster::check_cancelled(cancelled)?;
            if !thumbnails.iter().any(|page| page.matches_bounds(bounds)) {
                thumbnails.push(self.prepare(&raster, bounds, false)?);
            }
        }

        Ok(thumbnails)
    }

    pub(crate) fn render_cached(
        &self,
        pdf: &Path,
        cached_image: &Path,
        revision: PdfRevision,
        bounds: Size,
        cancelled: &AtomicBool,
    ) -> io::Result<Thumbnail> {
        let raster = cached_raster(pdf, cached_image, revision, cancelled)?;
        self.prepare(&raster, bounds, false)
    }

    pub(crate) fn render(
        &self,
        pdf: &Path,
        bounds: Size,
        cancelled: &AtomicBool,
    ) -> io::Result<Thumbnail> {
        let raster = first_page(pdf, cancelled)?;
        self.prepare(&raster, bounds, false)
    }

    pub(crate) fn render_page(
        &self,
        pdf: &Path,
        revision: PdfRevision,
        page: NonZeroUsize,
        bounds: Size,
        cancelled: &AtomicBool,
    ) -> io::Result<Thumbnail> {
        revision.check(pdf)?;
        let raster = page_raster(pdf, page, cancelled)?;
        revision.check(pdf)?;

        self.prepare(&raster, bounds, true)
    }

    fn prepare(
        &self,
        raster: &DynamicImage,
        bounds: Size,
        reader_page: bool,
    ) -> io::Result<Thumbnail> {
        let cell = self.0.cell();
        let rows_per_column = f64::from(raster.height()) * f64::from(cell.width)
            / (f64::from(raster.width()) * f64::from(cell.height));
        let size = fitted_size(bounds, rows_per_column);
        let (page, backdrop) = self.0.prepare_thumbnail(raster, size, reader_page)?;

        Ok(Thumbnail {
            page,
            backdrop,
            size,
            rows_per_column,
        })
    }

    pub(crate) fn delete(&self, writer: &mut impl io::Write, id: NonZeroU32) -> io::Result<()> {
        if let GraphicsBackend::Kitty(terminal) = &self.0 {
            terminal.delete(writer, id)?;
        }

        Ok(())
    }
}

fn cached_raster(
    pdf: &Path,
    image: &Path,
    revision: PdfRevision,
    cancelled: &AtomicBool,
) -> io::Result<DynamicImage> {
    raster::check_cancelled(cancelled)?;
    revision.check(pdf)?;
    let raster = match read_cached_image(image) {
        Some(raster) => raster,
        None => {
            let snapshot = cover_snapshot(pdf, revision, cancelled)?;
            let raster = first_page(snapshot.path(), cancelled)?;
            let _ = write_cached_image(image, &raster, pdf, revision);
            raster
        }
    };

    raster::check_cancelled(cancelled)?;
    revision.check(pdf)?;

    Ok(raster)
}

// MuPDF opens its input by name. On a cache miss give it a private copy
// so a link retargeted during rendering cannot poison another PDF's cover.
fn cover_snapshot(
    pdf: &Path,
    revision: PdfRevision,
    cancelled: &AtomicBool,
) -> io::Result<NamedTempFile> {
    let mut source = BufReader::new(revision.open(pdf)?);
    let mut snapshot = NamedTempFile::new()?;

    loop {
        raster::check_cancelled(cancelled)?;
        let bytes = source.fill_buf()?;
        if bytes.is_empty() {
            break;
        }

        snapshot.write_all(bytes)?;
        let count = bytes.len();
        source.consume(count);
    }

    revision.check(pdf)?;
    Ok(snapshot)
}

pub(super) fn first_page(path: &Path, cancelled: &AtomicBool) -> io::Result<DynamicImage> {
    page_raster(path, NonZeroUsize::MIN, cancelled)
}

fn page_raster(
    path: &Path,
    page: NonZeroUsize,
    cancelled: &AtomicBool,
) -> io::Result<DynamicImage> {
    let source = PageSource {
        pdf_path: path.to_owned(),
        page,
    };
    let bounds = (PDF_THUMBNAIL_EDGE_PIXELS, PDF_THUMBNAIL_EDGE_PIXELS);
    let raster = raster::render(&source, cancelled, bounds)?;
    raster::check_cancelled(cancelled)?;

    Ok(raster)
}

fn read_cached_image(path: &Path) -> Option<DynamicImage> {
    let file = crate::pdf::open_pdf_file(path).ok()?;

    // Allow one pixel for rounding when scaling the page.
    let max_edge = PDF_THUMBNAIL_EDGE_PIXELS + raster::RASTER_ROUNDING_PIXELS;
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_edge);
    limits.max_image_height = Some(max_edge);

    let mut image = ImageReader::with_format(BufReader::new(file), ImageFormat::Png);
    image.limits(limits);
    image.decode().ok()
}

fn write_cached_image(
    path: &Path,
    image: &DynamicImage,
    pdf: &Path,
    revision: PdfRevision,
) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing thumbnail directory"))?;
    fs::create_dir_all(directory)?;
    if !fs::symlink_metadata(directory)?.is_dir() {
        return Ok(());
    }
    let mut staged = NamedTempFile::new_in(directory)?;

    image
        .write_to(staged.as_file_mut(), ImageFormat::Png)
        .map_err(io::Error::other)?;

    if crate::pdf::can_refresh_sidecar(path)? && PdfRevision::read(pdf)? == revision {
        staged.persist(path)?;
    }

    Ok(())
}

fn fitted_size(bounds: Size, rows_per_column: f64) -> Size {
    let columns_at_full_height = (f64::from(bounds.height) / rows_per_column).floor() as u16;
    let width = bounds.width.min(columns_at_full_height.max(1));
    let height = ((f64::from(width) * rows_per_column).ceil() as u16).clamp(1, bounds.height);

    Size::new(width, height)
}

pub(crate) struct Thumbnail {
    page: PreparedPage,
    backdrop: Option<PreparedPage>,
    size: Size,
    rows_per_column: f64,
}

impl Thumbnail {
    pub(crate) fn needs_staged_upload(&self) -> bool {
        self.page.needs_staged_upload()
    }

    pub(crate) fn stage_upload(&mut self, writer: &mut impl io::Write) -> io::Result<UploadCheck> {
        self.page
            .advance_staged_upload(writer, Instant::now(), true)
    }

    pub(crate) fn fits(&self, bounds: Size) -> bool {
        self.size.width <= bounds.width && self.size.height <= bounds.height
    }

    pub(crate) fn matches_bounds(&self, bounds: Size) -> bool {
        fitted_size(bounds, self.rows_per_column) == self.size
    }

    pub(crate) fn width(&self) -> u16 {
        self.size.width
    }

    pub(crate) fn height(&self) -> u16 {
        self.size.height
    }

    pub(crate) fn draw_rows(
        &mut self,
        frame: &mut Frame,
        bounds: Rect,
        rows: Range<u16>,
        dimmed: bool,
    ) -> Option<String> {
        self.draw_rows_from(frame, bounds, rows, dimmed, bounds.x)
    }

    pub(crate) fn draw_rows_from(
        &mut self,
        frame: &mut Frame,
        bounds: Rect,
        rows: Range<u16>,
        dimmed: bool,
        visible_left: u16,
    ) -> Option<String> {
        // Center against the full thumbnail, then slice the prepared image at the list edge.
        let image_top = (bounds.height - self.size.height) / 2;
        let top = image_top.max(rows.start);
        let bottom = (image_top + self.size.height).min(rows.end);
        if top >= bottom {
            return None;
        }

        let x = bounds.x + (bounds.width - self.size.width) / 2;
        let y = bounds.y + top - rows.start;
        let left = visible_left.saturating_sub(x);
        if left >= self.size.width {
            return None;
        }
        let area = Rect::new(x + left, y, self.size.width - left, bottom - top);

        // Sixel paints a rectangle. Use individual cells where a dialog can cover the image.
        if dimmed && matches!(self.page, PreparedPage::Fixed { .. }) {
            self.page
                .draw_cell_raster(frame, area, top - image_top, left);
            return None;
        }

        if dimmed && let Some(backdrop) = &mut self.backdrop {
            backdrop.draw(frame, area, top - image_top, left);

            return take_upload(&mut frame.buffer_mut()[area.as_position()]);
        }

        // A thumbnail can be partly covered by the drawer. Keep explicit
        // source columns even when the page was uploaded ahead of the draw.
        self.page.draw_slice(
            frame,
            area,
            top - image_top,
            left,
            true,
            &std::cell::OnceCell::new(),
        );
        None
    }

    pub(crate) fn uploaded_ids(&self) -> impl Iterator<Item = NonZeroU32> {
        self.uploaded_id()
            .into_iter()
            .chain(self.backdrop.as_ref().and_then(PreparedPage::uploaded_id))
    }

    pub(crate) fn uploaded_id(&self) -> Option<NonZeroU32> {
        self.page.uploaded_id()
    }
}

// A dialog can erase the first cell while leaving other rows visible.
// Send the one-time Kitty upload separately so clipping cannot discard it.
pub(super) fn take_upload(first: &mut Cell) -> Option<String> {
    let symbol = first.symbol();
    let start = symbol.find(super::KITTY_PLACEHOLDER)?;
    if start == 0 {
        return None;
    }

    let upload = symbol[..start].to_owned();
    let placeholder = symbol[start..].to_owned();
    first.set_symbol(&placeholder);
    Some(upload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_artwork_uses_native_pixels_across_the_pdf_limit_and_bounds_extreme_uploads() {
        use crate::page_graphics::PageGraphics;

        for edge in [479, 480, 481, 1600] {
            let renderer = PageGraphics::for_test_with_cell(edge, edge).thumbnail_renderer();
            let icon = renderer.square_icon(1, 1, IconDimming::Fade, |pixels| {
                assert_eq!(pixels, u32::from(edge));
                Some(DynamicImage::new_rgba8(pixels, pixels))
            });
            assert!(icon.is_some());
        }

        let renderer = PageGraphics::for_test_with_cell(1600, 1600).thumbnail_renderer();
        let icon = renderer.square_icon(8, 8, IconDimming::Darken, |pixels| {
            assert_eq!(pixels, 1600);
            Some(DynamicImage::new_rgba8(pixels, pixels))
        });
        assert_eq!(icon.unwrap().size, Size::new(8, 8));
    }

    #[test]
    fn drawer_clipping_does_not_change_ordinary_thumbnail_rows() {
        use ratatui::{Terminal, backend::TestBackend, buffer::Cell};

        let bounds = Rect::new(2, 1, 8, 8);
        // White paper remains distinct from an empty cell in monochrome too.
        let paper = image::RgbImage::from_pixel(8, 16, image::Rgb([255; 3]));
        let mut thumbnail = ThumbnailRenderer::default()
            .prepare(&paper.into(), bounds.as_size(), false)
            .unwrap();
        let mut terminal = Terminal::new(TestBackend::new(12, 10)).unwrap();
        let drawer_right = 6;

        let mut render = |clipped: bool| {
            let frame = terminal
                .draw(|frame| {
                    if clipped {
                        thumbnail.draw_rows_from(frame, bounds, 1..7, false, drawer_right);
                    } else {
                        thumbnail.draw_rows(frame, bounds, 1..7, false);
                    }
                })
                .unwrap();
            frame.buffer.clone()
        };

        let ordinary = render(false);
        let clipped = render(true);
        assert_ne!(ordinary[(bounds.x, bounds.y)], Cell::default());
        assert_ne!(ordinary[(drawer_right, bounds.y)], Cell::default());
        for x in bounds.left()..bounds.right() {
            let expected = if x < drawer_right {
                Cell::default()
            } else {
                ordinary[(x, bounds.y)].clone()
            };
            assert_eq!(clipped[(x, bounds.y)], expected);
        }
        assert_eq!(render(false), ordinary);
    }

    #[test]
    fn fading_an_icon_reduces_opacity_without_darkening_its_ink() {
        let mut pixel = image::Rgba([110, 148, 204, 200]);
        IconDimming::Fade.apply(&mut pixel);
        assert_eq!(pixel, image::Rgba([110, 148, 204, 100]));
    }

    #[test]
    fn missing_pdf_icon_leaves_equal_margins_in_even_and_odd_slots() {
        let renderer = ThumbnailRenderer(GraphicsBackend::Kitty(
            super::super::terminal::KittyTerminal {
                cell: ratatui_image::FontSize::new(9, 20),
                tmux: false,
                compress: false,
                recovery_client: None,
            },
        ));

        let saved = renderer.missing_pdf_icon(3, 12).unwrap();
        assert_eq!(saved.size, Size::new(8, 3));

        let narrow = renderer.missing_pdf_icon(3, 11).unwrap();
        assert_eq!(narrow.size, Size::new(7, 3));
        assert!(renderer.missing_pdf_icon(3, 6).is_none());
    }

    #[test]
    fn unchanged_revision_reuses_the_persisted_cover_without_rasterizing() {
        let directory = tempfile::tempdir().unwrap();
        let pdf = directory.path().join("paper.pdf");
        let cover = directory.path().join("cover.png");
        fs::write(&pdf, b"cannot be rasterized").unwrap();
        let revision = PdfRevision::read(&pdf).unwrap();

        let image = DynamicImage::new_rgb8(12, 16);
        write_cached_image(&cover, &image, &pdf, revision).unwrap();

        let cancelled = AtomicBool::new(false);
        let cached = cached_raster(&pdf, &cover, revision, &cancelled).unwrap();
        assert_eq!(cached, image);
    }

    #[cfg(unix)]
    #[test]
    fn a_retargeted_link_cannot_mix_cover_sources() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let link = directory.path().join("paper.pdf");
        let first = fs::canonicalize("app/tests/fixtures/pixel-smoke.pdf").unwrap();
        let second = fs::canonicalize("app/tests/fixtures/graphics-pages.pdf").unwrap();
        symlink(&first, &link).unwrap();

        let revision = PdfRevision::read(&link).unwrap();
        let cancelled = AtomicBool::new(false);
        let snapshot = cover_snapshot(&link, revision, &cancelled).unwrap();

        fs::remove_file(&link).unwrap();
        symlink(&second, &link).unwrap();
        assert_eq!(
            revision.open(&link).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(cover_snapshot(&link, revision, &cancelled).is_err());
        let rendered = first_page(snapshot.path(), &cancelled).unwrap();

        fs::remove_file(&link).unwrap();
        symlink(&first, &link).unwrap();
        revision.check(&link).unwrap();
        assert_eq!(rendered, first_page(&first, &cancelled).unwrap());
        assert_ne!(rendered, first_page(&second, &cancelled).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn thumbnail_reads_skip_linked_pipes() {
        let directory = tempfile::tempdir().unwrap();
        let cover = directory.path().join("cover.png");

        crate::pdf::check_linked_pipe(cover.clone(), move || {
            assert!(PdfRevision::read(&cover).is_err());
            assert!(read_cached_image(&cover).is_none());
        });
    }

    #[cfg(unix)]
    #[test]
    fn rebuilding_a_thumbnail_does_not_detach_a_link() {
        let directory = tempfile::tempdir().unwrap();
        let pdf = directory.path().join("paper.pdf");
        let cover = directory.path().join("cover.png");
        let original = directory.path().join("local.png");
        fs::write(&pdf, b"fixture").unwrap();
        fs::write(&original, b"local image").unwrap();
        std::os::unix::fs::symlink(&original, &cover).unwrap();

        let revision = PdfRevision::read(&pdf).unwrap();
        let image = DynamicImage::new_rgb8(12, 16);
        write_cached_image(&cover, &image, &pdf, revision).unwrap();

        assert_eq!(fs::read_link(cover).unwrap(), original);
        assert_eq!(fs::read(original).unwrap(), b"local image");
    }

    #[test]
    fn page_thumbnail_rejects_a_replaced_pdf_before_rasterizing() {
        let file = NamedTempFile::new().unwrap();
        let path = file.path();
        let revision = PdfRevision::read(path).unwrap();
        fs::write(path, b"replacement").unwrap();

        let result = ThumbnailRenderer::default().render_page(
            path,
            revision,
            NonZeroUsize::MIN,
            Size::new(12, 6),
            &AtomicBool::new(false),
        );

        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
    }
}
