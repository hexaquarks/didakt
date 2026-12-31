use std::{
    io::{self, Write},
    path::Path,
    process::Stdio,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

use serde::Deserialize;

use super::{CachedPdfRevision, PdfDocument};
use crate::library::ReadingPosition;

const LOAD_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Deserialize)]
pub(crate) struct Destination {
    pub page: usize,
    pub top: f64,
    pub left: f64,
}

impl Destination {
    pub fn position(self) -> ReadingPosition {
        // ReadingPosition scales a source row to each new rendered height.
        // Preserve sub-row precision even across multiple changes in width.
        const SOURCE_ROWS: u32 = 1_000_000;
        ReadingPosition {
            page: self.page,
            pdf_scroll_row: (self.top * f64::from(SOURCE_ROWS)) as u32,
            pdf_scroll_page_rows: SOURCE_ROWS,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Section {
    pub title: String,
    pub parent: Option<usize>,
    pub destination: Option<Destination>,
}

pub(crate) fn load(document: &PdfDocument) -> io::Result<Receiver<io::Result<Vec<Section>>>> {
    let path = document.path().to_owned();
    let pages = document.page_count();
    let revision = CachedPdfRevision::read_regular(&path)?;
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("pdf-outline".into())
        .spawn(move || {
            let _ = sender.send(read(&path, pages, revision));
        })?;

    Ok(receiver)
}

fn read(path: &Path, pages: usize, revision: CachedPdfRevision) -> io::Result<Vec<Section>> {
    let mut script = tempfile::NamedTempFile::new()?;
    script.write_all(include_bytes!("outline.js"))?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let output = runtime.block_on(async {
        let mut command = tokio::process::Command::new("mutool");
        command.arg("run").arg(script.path()).arg(path);
        command
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        tokio::time::timeout(LOAD_TIMEOUT, command.output()).await?
    })?;

    if !output.status.success() || CachedPdfRevision::read_regular(path)? != revision {
        return Err(io::Error::other("Could not read PDF outline"));
    }

    let mut sections: Vec<Section> = serde_json::from_slice(&output.stdout)?;
    for (index, section) in sections.iter_mut().enumerate() {
        if section.parent.is_some_and(|parent| parent >= index) {
            return Err(io::Error::other("Invalid PDF outline hierarchy"));
        }
        section.destination = section
            .destination
            .filter(|target| (1..=pages).contains(&target.page));

        section.title = section
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        section.title.retain(|ch| !ch.is_control());
        if section.title.is_empty() {
            section.title = "Untitled".into();
        }
    }
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_keeps_offsets_and_rejects_stale_document_revisions() {
        let path = Path::new("app/tests/fixtures/outline.pdf");
        let revision = CachedPdfRevision::read_regular(path).unwrap();
        let sections = read(path, 3, revision).unwrap();
        assert_eq!(sections[1].parent, Some(0));
        let target = sections[1].destination.unwrap();
        assert_eq!(target.page, 2);
        assert_eq!(target.top, 0.05);
        assert_eq!(target.left, 0.18);
        assert!(sections.last().unwrap().destination.is_none());

        let old =
            CachedPdfRevision::read_regular(Path::new("app/tests/fixtures/physical-pages.pdf"))
                .unwrap();
        assert!(read(path, 3, old).is_err());
    }
}
