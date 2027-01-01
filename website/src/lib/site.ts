export const repository = 'https://github.com/hexaquarks/didakt';
export const version = import.meta.env.DIDAKT_VERSION;
export const download = `${repository}/releases/tag/v${version}`;
export const brew = 'brew install hexaquarks/tap/didakt';
export const cargo = `cargo install --locked --git ${repository} --tag v${version}`;

export const examples = ['browse', 'sections', 'notes', 'citations'] as const;
export type Example = (typeof examples)[number];

export const links = [
    { label: 'Playground', href: '/#playground' },
    { label: 'Docs', href: '/docs/' },
    { label: 'Shortcuts', href: '/shortcuts/' },
    { label: 'Changelog', href: '/changelog/' }
];
