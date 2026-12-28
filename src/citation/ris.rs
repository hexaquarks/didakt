use super::{Kind, Paper, Record, clean};
use std::fmt::Write;

pub(crate) fn format_ris(papers: &[&Paper]) -> String {
    let mut output = String::new();
    for paper in papers {
        let record = Record::new(paper);
        let kind = match record.kind {
            Kind::Preprint => "MANSCPT",
            Kind::Report => "RPRT",
            Kind::Article => "JOUR",
            Kind::Proceedings => "CONF",
            Kind::Other => "GEN",
        };

        field(&mut output, "TY", kind);
        field(&mut output, "TI", &record.title);
        for author in &record.authors {
            field(&mut output, "AU", &author.ris());
        }
        field(&mut output, "AB", &paper.summary);

        if let Some(year) = record.year {
            field(&mut output, "PY", &year.to_string());
        }
        let publication = paper.publication.as_deref();
        if let Some(date) = paper.published_at
            && !matches!(paper.id, crate::paper::PaperId::Zotero { .. })
            && publication.and_then(|p| p.journal_year).is_none()
        {
            field(
                &mut output,
                "DA",
                &date.date().to_string().replace('-', "/"),
            );
        }

        for (tag, value) in [
            ("M1", record.report_number.as_deref()),
            ("T2", record.venue.as_deref()),
            ("VL", record.volume.as_deref()),
            ("IS", record.issue.as_deref()),
            ("SP", publication.and_then(|p| p.first_page.as_deref())),
            ("EP", publication.and_then(|p| p.last_page.as_deref())),
            ("DO", record.doi.as_deref()),
        ] {
            if let Some(value) = value {
                field(&mut output, tag, value);
            }
        }

        identifiers_and_links(&mut output, paper);
        output.push_str("ER  -\n");
    }
    output
}

fn identifiers_and_links(output: &mut String, paper: &Paper) {
    let Some(identifier) = paper.id.public_id() else {
        return;
    };
    // Zotero ignores ID but imports AN as the archive location.
    field(output, "ID", &identifier);
    let mut accession = paper.id.label();
    if let Some(medline) = paper.medline_id() {
        write!(accession, " ({medline})").unwrap();
    }
    field(output, "AN", &accession);
    field(output, "UR", &paper.id.source_url());

    // Download links can carry short-lived credentials. Keep only public,
    // query-free PDF links alongside the stable source URL.
    let pdf = paper.pdf_url.trim();
    if !pdf.is_empty()
        && !pdf.contains(char::is_whitespace)
        && let Some(url) = crate::pdf::external_url(pdf)
        && url.query().is_none()
    {
        field(output, "L1", url.as_str());
    }
}

fn field(output: &mut String, tag: &str, value: &str) {
    // Keep imported metadata on one physical line even when it contains RIS tags.
    let value = clean(value);
    if !value.is_empty() {
        writeln!(output, "{tag}  - {value}").unwrap();
    }
}
