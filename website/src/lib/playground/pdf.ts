import worker from 'pdfjs-dist/build/pdf.worker.min.mjs?url';
import { getDocument, GlobalWorkerOptions, TextLayer, type PDFDocumentProxy } from 'pdfjs-dist';

GlobalWorkerOptions.workerSrc = worker;

export function loadPdf(id: string, data?: Uint8Array) {
    return getDocument({
        ...(data ? { data } : { url: '/papers/' + id + '.pdf' }),
        wasmUrl: new URL('/decoders/', location.origin).href,
        useWorkerFetch: true
    });
}

export async function pageTexts(pdf: PDFDocumentProxy) {
    const pages: string[] = [];

    for (let index = 1; index <= pdf.numPages; index++) {
        const page = await pdf.getPage(index);
        const { items } = await page.getTextContent();
        pages.push(items.map((item) => ('str' in item ? item.str : '')).join(' '));
    }

    return pages;
}

export async function drawPage(
    pdf: PDFDocumentProxy,
    number: number,
    width: number,
    thumbnail: boolean,
    signal: AbortSignal
) {
    const page = await pdf.getPage(number);
    signal.throwIfAborted();

    // Keep a readable backing store on standard displays and bound memory at high zoom.
    const resolution = Math.min(Math.max(devicePixelRatio, 2), 2400 / width);
    const scale = width / page.getViewport({ scale: 1 }).width;
    const viewport = page.getViewport({ scale: scale * resolution });
    const canvas = document.createElement('canvas');
    canvas.width = Math.ceil(viewport.width);
    canvas.height = Math.ceil(viewport.height);
    canvas.setAttribute('aria-hidden', 'true');

    const render = page.render({ canvas, viewport });
    signal.addEventListener('abort', () => render.cancel(), { once: true });
    await render.promise;
    signal.throwIfAborted();

    if (thumbnail) {
        return [canvas];
    }

    const text = document.createElement('div');
    text.className = 'pdf-text';
    text.style.setProperty('--total-scale-factor', String(scale));
    const layer = new TextLayer({
        textContentSource: page.streamTextContent(),
        container: text,
        viewport: page.getViewport({ scale })
    });

    signal.addEventListener('abort', () => layer.cancel(), { once: true });
    await layer.render();
    signal.throwIfAborted();

    return [canvas, text];
}
