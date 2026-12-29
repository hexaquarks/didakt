import source from '../../../../data/catalog/subjects.tsv?raw';
import aliases from '../../../../data/catalog/aliases.tsv?raw';
import europe from '../../../../data/catalog/europe-pmc.tsv?raw';
import doaj from '../../../../data/catalog/doaj.tsv?raw';
import repositories from '../../../../data/catalog/repositories.tsv?raw';

const repositoryNames = {
    hal: 'HAL',
    psyarxiv: 'PsyArXiv',
    osti: 'OSTI',
    worldbank: 'World Bank',
    elife: 'eLife',
    usgs: 'USGS'
} as const;

export const providers = [
    'OpenAlex',
    'arXiv',
    'Europe PMC',
    'DOAJ',
    ...Object.values(repositoryNames)
] as const;
export type Provider = (typeof providers)[number];

interface SubjectRow {
    code: string;
    name: string;
    path: string[];
    children: SubjectRow[];
    terms: string;
    routes: Provider[];
}

function rows(text: string) {
    return text
        .trimEnd()
        .split(/\r?\n/)
        .slice(1)
        .map((line) => line.split('\t'));
}

function catalog() {
    const aliasesById = new Map<string, string[]>();
    for (const [alias, id] of rows(aliases)) {
        const names = aliasesById.get(id) ?? [];
        names.push(alias);
        aliasesById.set(id, names);
    }
    const europeById = new Map(rows(europe).map(([id, key]) => [id, key]));
    const doajIds = new Set(rows(doaj).map(([id]) => id));
    const repositoriesById = new Map<string, Provider[]>();
    for (const [id, key] of rows(repositories)) {
        const [prefix] = key.split(':');
        const provider = repositoryNames[prefix as keyof typeof repositoryNames];
        if (!provider) {
            throw new Error('Unknown repository in the subject catalog: ' + prefix);
        }

        const names = repositoriesById.get(id) ?? [];
        names.push(provider);
        repositoriesById.set(id, names);
    }

    const byId = new Map<string, SubjectRow>();
    const roots: SubjectRow[] = [];

    // Rust Browse starts at fields. Domains and folded topic routes never appear in All.
    for (const [id, parentId, code, openAlex, arxiv, , name] of rows(source)) {
        if (openAlex.startsWith('domain:')) {
            continue;
        }
        const parent = openAlex.startsWith('field:') ? undefined : byId.get(parentId);
        const path = parent ? [...parent.path, parent.code] : [];
        const routes: Provider[] = [];
        if (arxiv !== '-') {
            routes.push('arXiv');
        }
        if (openAlex !== '-') {
            routes.push('OpenAlex');
        }
        if (europeById.has(id)) {
            routes.push('Europe PMC');
        }
        if (doajIds.has(id)) {
            routes.push('DOAJ');
        }

        routes.push(...(repositoriesById.get(id) ?? []));

        const terms = [code, name, ...(aliasesById.get(id) ?? []), europeById.get(id), arxiv]
            .join(' ')
            .toLowerCase();
        const row: SubjectRow = { code, name, path, children: [], terms, routes };
        byId.set(id, row);
        (parent?.children ?? roots).push(row);
    }

    function flatten(siblings: SubjectRow[]): SubjectRow[] {
        siblings.sort((a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1));
        return siblings.flatMap((row) => [row, ...flatten(row.children)]);
    }
    return flatten(roots);
}

export const ordered = catalog();
const byCode = new Map(ordered.map((row) => [row.code, row]));
export const subjects: Record<string, string> = Object.fromEntries(
    ordered.map((row) => [row.code, row.name])
);

export function includesSubject(parent: string, codes: string[]) {
    return codes.some((code) => code === parent || byCode.get(code)?.path.includes(parent));
}

export function available(row: SubjectRow, provider: Provider[]) {
    return row.routes.some((route) => provider.includes(route));
}

export function subjectRows(
    expanded: string[],
    filter: string,
    favorites: string[] | undefined,
    provider: Provider[]
) {
    const term = filter.trim().toLowerCase();
    const words = term.split(/\s+/);
    const branches = new Set<string>();
    for (const row of ordered) {
        if (available(row, provider)) {
            for (const ancestor of row.path) branches.add(ancestor);
        }
    }

    const matches = new Set<string>();
    const included = new Set<string>();
    for (const row of ordered) {
        if (!branches.has(row.code) && !available(row, provider)) continue;
        if (!words.every((word) => row.terms.includes(word))) continue;
        matches.add(row.code);
        included.add(row.code);
        for (const ancestor of row.path) included.add(ancestor);
    }

    const entries = ordered.filter((row) => {
        if (favorites) {
            return favorites.includes(row.code) && matches.has(row.code) && available(row, provider);
        }
        if (!branches.has(row.code) && !available(row, provider)) return false;
        return term ? included.has(row.code) : row.path.every((code) => expanded.includes(code));
    });
    const preferred =
        entries.find((row) => row.code.toLowerCase() === term || row.name.toLowerCase() === term) ??
        entries.find((row) => matches.has(row.code)) ??
        entries[0];
    return { entries, preferred, branches };
}

export const coverage: Record<Provider, [string, number, string]> = {
    OpenAlex: ['All disciplines', 5, '~199M'],
    arXiv: ['Physics, math & computing', 3, '3M+'],
    'Europe PMC': ['Medicine & life sciences', 4, '46M+'],
    DOAJ: ['Open access across fields', 3, '~1.4M'],
    HAL: ['Sciences & humanities', 3, '~1.6M'],
    PsyArXiv: ['Psychology & behavior', 2, '~55K'],
    OSTI: ['Energy & physical sciences', 3, '~2.4M'],
    'World Bank': ['Development economics', 2, '~11K'],
    eLife: ['Biology & medicine', 2, '~15K'],
    USGS: ['Geology, water & ecology', 1, '~4.8K']
};
