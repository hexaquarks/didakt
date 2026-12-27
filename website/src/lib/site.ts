export const repository = 'https://github.com/hexaquarks/didakt';
export const release = 'v0.3.0';
export const brew = 'brew install hexaquarks/tap/didakt';
export const cargo = 'cargo install --locked --git ' + repository + ' --tag ' + release;

export const examples = ['browse', 'sections', 'notes', 'citations'] as const;
export type Example = (typeof examples)[number];

export const links = [
    { label: 'Playground', href: '/#playground' },
    { label: 'Docs', href: '/docs/' },
    { label: 'Shortcuts', href: '/shortcuts/' }
];
