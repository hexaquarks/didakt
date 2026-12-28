import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { publishedPapers } from '../../lib/playground/published';

export const prerender = true;

const packages = [
    '@fontsource-variable/jetbrains-mono',
    '@lucide/svelte',
    'pdfjs-dist',
    'pdf-lib',
    '@pdf-lib/standard-fonts',
    '@pdf-lib/upng',
    'pako',
    'tslib',
    'svelte',
    '@sveltejs/kit',
    'devalue',
    'esm-env',
    'cookie'
];

function notice(name: string) {
    let file = 'LICENSE';
    if (['svelte', 'pdf-lib', '@pdf-lib/standard-fonts'].includes(name)) file = 'LICENSE.md';
    if (name === 'tslib') file = 'LICENSE.txt';
    const license = readFileSync(join('node_modules', name, file), 'utf8');
    const title = name === 'pdfjs-dist' ? 'PDF.js\nCopyright 2024 Mozilla Foundation' : name;

    return title + '\n\n' + license.trim();
}

function paperNotices() {
    const sources = publishedPapers.map((paper) =>
        [
            paper.title,
            paper.authors.join(', ') + ' (' + paper.year + '). PLOS ONE.',
            'https://doi.org/10.1371/journal.pone.' + paper.id
        ].join('\n')
    );

    return [
        'Playground papers and page previews',
        'Creative Commons Attribution. Copyright remains with the authors. See each PDF for its notice.',
        'https://journals.plos.org/plosone/s/licenses-and-copyright',
        'The 2014 papers use CC BY 4.0. https://creativecommons.org/licenses/by/4.0/',
        'The walkthrough adds labels and results to figure 1 from Jelbert et al. (2014).',
        '',
        sources.join('\n\n')
    ].join('\n');
}

// The static build carries the license text for the installed versions.
export function GET() {
    const didakt = 'Didakt\n\n' + readFileSync('../LICENSE', 'utf8').trim();
    const decoder = ['LICENSE_JBIG2', 'LICENSE_PDFJS_JBIG2', 'LICENSE_QCMS', 'LICENSE_PDFJS_QCMS'].map(
        (filename) => readFileSync(join('node_modules/pdfjs-dist/wasm', filename), 'utf8').trim()
    );
    const raven =
        'Raven engraving, Philip Henry Gosse, Natural History, Birds (1849). Public domain.\n' +
        'https://commons.wikimedia.org/wiki/File:Natural_History,_Birds_-_Raven.jpg';
    const notices = [didakt, paperNotices(), raven, ...packages.map(notice), ...decoder].join(
        '\n\n----------\n\n'
    );

    return new Response(notices, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
}
