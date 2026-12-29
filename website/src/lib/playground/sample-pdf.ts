import { PDFDocument, StandardFonts, rgb } from 'pdf-lib';
import type { Paper } from './papers';

const ink = rgb(0.1, 0.16, 0.2);
const accent = rgb(0.04, 0.36, 0.39);

// Create only the requested report. The reader uses the same PDF.js path as the published papers.
export async function samplePdf(paper: Paper) {
    const data = paper.sample!;
    const pdf = await PDFDocument.create();
    const roman = await pdf.embedFont(StandardFonts.TimesRoman);
    const bold = await pdf.embedFont(StandardFonts.TimesRomanBold);
    const sans = await pdf.embedFont(StandardFonts.Helvetica);
    pdf.setTitle('Fictional sample — ' + paper.title);
    pdf.setAuthor('Didakt playground');

    function sheet(number: number) {
        const page = pdf.addPage([612, 791]);
        page.drawText('DIDAKT     /     FICTIONAL SAMPLE     /     ' + paper.subjects[0], {
            x: 52,
            y: 740,
            font: sans,
            size: 11,
            color: accent
        });
        page.drawLine({ start: { x: 52, y: 724 }, end: { x: 560, y: 724 }, color: accent });
        page.drawText('Simulated data and authors. Do not cite as research.', {
            x: 52,
            y: 38,
            font: sans,
            size: 11,
            color: ink
        });
        page.drawText(number + ' / 2', { x: 532, y: 38, font: sans, size: 11, color: ink });
        return page;
    }

    const first = sheet(1);
    const text = { x: 52, maxWidth: 505, font: roman, size: 16, lineHeight: 23, color: ink };
    const heading = { ...text, font: bold, size: 19, color: accent };
    first.drawText(paper.title, { ...text, y: 669, font: bold, size: 26, lineHeight: 29 });
    first.drawText(paper.authors.join(' and ') + '     /     ' + paper.published, {
        x: 52,
        y: 566,
        font: sans,
        size: 12,
        color: ink
    });
    first.drawText('Abstract', { ...heading, y: 508 });
    first.drawText(paper.summary, { ...text, y: 475 });
    first.drawText('Methods', { ...heading, y: 352 });
    first.drawText(
        `Two readers screened a simulated collection of reports on ${data.topic}. They kept one record per paper and set aside reviews, letters and duplicate editions. This left ${data.count} full texts.\n\nFor each paper, both readers asked the same question: did the authors ${data.criterion}? A positive rating required a passage that both readers could locate. When they disagreed, they compared their passages and read the surrounding paragraphs together.`,
        { ...text, y: 319 }
    );

    const second = sheet(2);
    second.drawText('Results', { ...heading, y: 667 });
    second.drawText(
        `The readers found supporting passages in ${data.found} of ${data.count} papers (${Math.round((data.found * 100) / data.count)}%). They could not confirm the criterion in the other ${data.count - data.found} papers.`,
        { ...text, y: 631 }
    );
    for (const [index, value] of [data.found, data.count - data.found].entries()) {
        const y = 522 - index * 52;
        second.drawText(index ? 'Unconfirmed' : 'Confirmed', { ...text, y });
        second.drawRectangle({
            x: 179,
            y: y - 3,
            width: (320 * value) / data.count,
            height: 18,
            color: accent
        });
        second.drawText(String(value), { ...text, x: 530, y });
    }
    second.drawText('Figure 1. Number of reports by final rating.', {
        x: 52,
        y: 417,
        font: sans,
        size: 12,
        color: ink
    });
    second.drawText('Limitations', { ...heading, y: 352 });
    second.drawText(
        data.limitation +
            ' A missing passage does not tell us what happened outside the report. These counts describe the texts in this exercise only.',
        { ...text, y: 319 }
    );
    if (paper.references.length) {
        second.drawText('Related reports', { ...heading, y: 192 });
        second.drawText(
            paper.references
                .map((id) =>
                    id.replace('sample-', 'Sample ').replace(/-(\d+)$/, (_, n) => '-' + (Number(n) + 1))
                )
                .join('    /    '),
            { ...text, y: 157 }
        );
    }
    return pdf.save();
}
