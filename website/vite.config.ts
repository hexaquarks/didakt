import { readFileSync } from 'node:fs';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

const manifest = readFileSync(new URL('../Cargo.toml', import.meta.url), 'utf8');
const version = manifest.match(/^version = "([^"]+)"/m)?.[1];
if (!version) {
    throw new Error('Missing Didakt package version');
}

export default defineConfig({
    define: { 'import.meta.env.DIDAKT_VERSION': JSON.stringify(version) },
    plugins: [sveltekit({ adapter: adapter() })],
    server: {
        fs: {
            allow: [
                '.',
                '../docs/assets/didakt-dark.svg',
                '../app/assets/empty',
                '../data/catalog/subjects.tsv',
                '../data/catalog/aliases.tsv',
                '../data/catalog/europe-pmc.tsv',
                '../data/catalog/doaj.tsv',
                '../data/catalog/repositories.tsv'
            ]
        }
    }
});
