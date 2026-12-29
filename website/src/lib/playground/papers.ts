import { publishedPapers } from './published';
import { makeSamples } from './samples';
import type { Provider } from './catalog';

export type Subject = string;

// The published files have no bookmarks. Positions are fractions of the original page.
export interface Destination {
    page: number;
    top: number;
    left?: number;
    zoom?: number;
}

export interface Section extends Destination {
    title: string;
    children?: Section[];
}

export interface Paper {
    sample?: {
        routes: Provider[];
        count: number;
        found: number;
        topic: string;
        limitation: string;
        criterion: string;
    };
    id: string;
    pmcid: string;
    published: string;
    shortTitle: string;
    title: string;
    authors: string[];
    year: number;
    issue: string;
    subjects: Subject[];
    pages: number;
    sections: Section[];
    references: string[];
    summary: string;
}

export { publishedPapers };
export const openingPaper = publishedPapers[0];
export const papers = [...publishedPapers, ...makeSamples()];
const index = new Map(papers.map((paper) => [paper.id, paper]));
const cited = new Map<string, Paper[]>();
for (const paper of papers) {
    for (const id of paper.references) {
        const entries = cited.get(id) ?? [];
        entries.push(paper);
        cited.set(id, entries);
    }
}
export function citing(id: string) {
    return cited.get(id) ?? [];
}

export function fromProvider(paper: Paper, provider: Provider) {
    if (provider === 'All providers') {
        return true;
    }
    if (paper.sample) {
        return paper.sample.routes.includes(provider);
    }

    // The six published studies are PLOS ONE articles.
    return provider === 'OpenAlex' || provider === 'Europe PMC' || provider === 'DOAJ';
}

export function paperById(id: string) {
    const paper = index.get(id);

    if (!paper) {
        throw new Error('Unknown paper in the sample library');
    }

    return paper;
}

export function doi(paper: Paper) {
    return paper.sample ? '' : '10.1371/journal.pone.' + paper.id;
}

export function byline(paper: Paper) {
    const lastName = paper.authors[0]
        .split(' ')
        .slice(1)
        .filter((word) => !word.endsWith('.'))
        .join(' ');
    return lastName + ' et al. (' + paper.year + ')';
}

export function matchesPaper(paper: Paper, query: string) {
    if (!query.trim()) return true;
    const terms = query.trim().toLowerCase().replaceAll("'", '’').split(/\s+/);
    const text = [
        paper.title,
        ...paper.authors,
        doi(paper),
        paper.pmcid,
        paper.published,
        paper.summary,
        paper.shortTitle
    ]
        .join(' ')
        .toLowerCase();

    return terms.every((word) => {
        if (word.startsWith('author:')) return paper.authors.join(' ').toLowerCase().includes(word.slice(7));
        if (word.startsWith('year:')) return String(paper.year) === word.slice(5);
        return text.includes(word);
    });
}
