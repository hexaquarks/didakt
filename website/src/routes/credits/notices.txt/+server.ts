import { readFileSync } from 'node:fs';
import { join } from 'node:path';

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

// The static build carries the license text for the installed versions.
export function GET() {
    const didakt = 'Didakt\n\n' + readFileSync('../LICENSE', 'utf8').trim();
    const decoder = ['LICENSE_JBIG2', 'LICENSE_PDFJS_JBIG2', 'LICENSE_QCMS', 'LICENSE_PDFJS_QCMS'].map(
        (filename) => readFileSync(join('node_modules/pdfjs-dist/wasm', filename), 'utf8').trim()
    );
    const notices = [didakt, ...packages.map(notice), ...decoder].join('\n\n----------\n\n');

    return new Response(notices, { headers: { 'Content-Type': 'text/plain; charset=utf-8' } });
}
