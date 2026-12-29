import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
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
