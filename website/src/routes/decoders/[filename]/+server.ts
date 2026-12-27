import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { error } from '@sveltejs/kit';
import type { EntryGenerator, RequestHandler } from './$types';

// PDF.js uses the JBIG2 decoder for the CCITT images in the earlier PLOS issues.
const decoders = [
    { filename: 'qcms_bg.wasm', type: 'application/wasm' },
    { filename: 'jbig2.wasm', type: 'application/wasm' },
    { filename: 'jbig2_nowasm_fallback.js', type: 'text/javascript' }
];

export const prerender = true;
export const entries: EntryGenerator = () => decoders.map(({ filename }) => ({ filename }));

export const GET: RequestHandler = async ({ params }) => {
    const decoder = decoders.find(({ filename }) => filename === params.filename);
    if (!decoder) {
        error(404, 'Unknown image decoder');
    }

    const bytes = await readFile(join('node_modules/pdfjs-dist/wasm', decoder.filename));
    return new Response(bytes, { headers: { 'Content-Type': decoder.type } });
};
