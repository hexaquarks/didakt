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

export const publishedPapers: Paper[] = [
    {
        id: '0092895',
        pmcid: 'PMC3966847',
        published: '2014-03-26',
        shortTitle: 'Water displacement',
        title: 'Using the Aesop’s Fable Paradigm to Investigate Causal Understanding of Water Displacement by New Caledonian Crows',
        authors: [
            'Sarah A. Jelbert',
            'Alex H. Taylor',
            'Lucy G. Cheke',
            'Nicola S. Clayton',
            'Russell D. Gray'
        ],
        year: 2014,
        issue: '9(3)',
        subjects: ['bio.ASZ', 'psy.ECP'],
        pages: 9,
        sections: [
            { title: 'Abstract', page: 1, top: 0.213 },
            { title: 'Introduction', page: 1, top: 0.529 },
            {
                title: 'Methods',
                page: 3,
                top: 0.267,
                children: [
                    { title: 'Ethics statement', page: 3, top: 0.29 },
                    { title: 'Subjects', page: 3, top: 0.345 },
                    { title: 'Initial training', page: 3, top: 0.506 },
                    { title: 'General procedure', page: 3, top: 0.747 },
                    { title: 'Specific procedure and materials', page: 3, top: 0.321, left: 0.5 }
                ]
            },
            { title: 'Figure 1. The six experiments', page: 4, top: 0 },
            {
                title: 'Results',
                page: 4,
                top: 0.701,
                left: 0.5,
                children: [
                    { title: 'Water or sand', page: 4, top: 0.848, left: 0.5 },
                    { title: 'Sinking or floating', page: 5, top: 0.461 },
                    { title: 'Solid or hollow', page: 5, top: 0.623 },
                    { title: 'Narrow or wide tubes', page: 5, top: 0.784 },
                    { title: 'Different water levels', page: 5, top: 0.175, left: 0.5 },
                    { title: 'U-tube', page: 5, top: 0.282, left: 0.5 }
                ]
            },
            { title: 'Discussion', page: 5, top: 0.442, left: 0.5 },
            { title: 'Supporting information', page: 8, top: 0.162 },
            { title: 'References', page: 8, top: 0.306 }
        ],
        references: ['0009345'],
        summary:
            'Crows dropped stones into water to reach a floating reward. They chose water over sand and sinking objects over floating ones. A hidden connection between tubes stumped them.'
    },
    {
        id: '0103049',
        pmcid: 'PMC4108369',
        published: '2014-07-23',
        shortTitle: 'The U-tube test',
        title: 'Modifications to the Aesop’s Fable Paradigm Change New Caledonian Crow Performances',
        authors: [
            'Corina J. Logan',
            'Sarah A. Jelbert',
            'Alexis J. Breen',
            'Russell D. Gray',
            'Alex H. Taylor'
        ],
        year: 2014,
        issue: '9(7)',
        subjects: ['bio.ASZ', 'psy.ECP'],
        pages: 9,
        sections: [
            { title: 'Abstract', page: 1, top: 0.211 },
            { title: 'Introduction', page: 1, top: 0.572 },
            {
                title: 'Methods',
                page: 2,
                top: 0.161,
                left: 0.5,
                children: [
                    { title: 'Subjects', page: 2, top: 0.266, left: 0.5 },
                    { title: 'Stone dropping', page: 2, top: 0.559, left: 0.5 },
                    { title: 'Multi-stone training', page: 2, top: 0.72, left: 0.5 },
                    { title: 'Water or sand', page: 3, top: 0.585 },
                    { title: 'Colored U-tube', page: 4, top: 0.493, left: 0.5 },
                    { title: 'Uncovered U-tube', page: 5, top: 0.257 },
                    { title: 'Analysis', page: 5, top: 0.235, left: 0.5 }
                ]
            },
            {
                title: 'Results',
                page: 5,
                top: 0.574,
                left: 0.5,
                children: [
                    { title: 'Colored U-tube', page: 6, top: 0.42, left: 0.5 },
                    { title: 'Uncovered U-tube', page: 6, top: 0.541, left: 0.5 },
                    { title: 'First choices', page: 6, top: 0.826, left: 0.5 }
                ]
            },
            { title: 'Discussion', page: 7, top: 0.459 },
            { title: 'References', page: 9, top: 0.178 }
        ],
        references: ['0092895', '0009345'],
        summary:
            'A follow-up study changed the water tubes and the number of stones available. One crow solved the colored U-tube task, but the experiment left open how she chose the right tube.'
    },
    {
        id: '0009345',
        pmcid: 'PMC2825261',
        published: '2010-02-22',
        shortTitle: 'String pulling',
        title: 'An Investigation into the Cognition Behind Spontaneous String Pulling in New Caledonian Crows',
        authors: [
            'Alex H. Taylor',
            'Felipe S. Medina',
            'Jennifer C. Holzhaider',
            'Lindsay J. Hearne',
            'Gavin R. Hunt',
            'Russell D. Gray'
        ],
        year: 2010,
        issue: '5(2)',
        subjects: ['bio.ASZ', 'psy.ECP'],
        pages: 7,
        sections: [
            { title: 'Abstract', page: 1, top: 0.203 },
            { title: 'Introduction', page: 1, top: 0.547 },
            {
                title: 'Materials and methods',
                page: 2,
                top: 0.392,
                left: 0.5,
                children: [
                    { title: 'Subjects', page: 2, top: 0.471, left: 0.5 },
                    { title: 'Materials', page: 3, top: 0.068 },
                    { title: 'General procedure', page: 3, top: 0.506 },
                    { title: 'Data analysis', page: 3, top: 0.772, left: 0.5 }
                ]
            },
            {
                title: 'Results',
                page: 4,
                top: 0.428,
                children: [
                    { title: 'Standard string pulling', page: 4, top: 0.452 },
                    { title: 'String discrimination', page: 5, top: 0.552, left: 0.5 }
                ]
            },
            { title: 'Discussion', page: 6, top: 0.403 },
            { title: 'References', page: 7, top: 0.491 }
        ],
        references: [],
        summary:
            'Pulling food up on a string got harder when crows could no longer see it rise. A mirror let two inexperienced birds perform as well as the practiced group.'
    },
    {
        id: '0006368',
        pmcid: 'PMC2715862',
        published: '2009-08-05',
        shortTitle: 'Ravens and keas',
        title: 'What You See Is What You Get? Exclusion Performances in Ravens and Keas',
        authors: [
            'Christian Schloegl',
            'Anneke Dierks',
            'Gyula K. Gajdon',
            'Ludwig Huber',
            'Kurt Kotrschal',
            'Thomas Bugnyar'
        ],
        year: 2009,
        issue: '4(8)',
        subjects: ['bio.ASZ', 'bio.EEBS', 'psy.ECP'],
        pages: 12,
        sections: [
            { title: 'Abstract', page: 1, top: 0.228 },
            { title: 'Introduction', page: 1, top: 0.665 },
            {
                title: 'Materials and methods',
                page: 2,
                top: 0.148,
                left: 0.5,
                children: [
                    { title: 'Food hidden in tubes', page: 2, top: 0.172, left: 0.5 },
                    { title: 'Food hidden under bowls', page: 4, top: 0.429, left: 0.5 },
                    { title: 'Analysis', page: 5, top: 0.595 }
                ]
            },
            {
                title: 'Results',
                page: 5,
                top: 0.108,
                left: 0.5,
                children: [
                    { title: 'Tubes', page: 5, top: 0.132, left: 0.5 },
                    { title: 'Bowls', page: 8, top: 0.112, left: 0.5 }
                ]
            },
            { title: 'Discussion', page: 8, top: 0.765, left: 0.5 },
            { title: 'References', page: 11, top: 0.421 }
        ],
        references: [],
        summary:
            'Keas found the baited tube more often. Ravens more often chose it by exclusion, using the empty tube as evidence for where the food must be.'
    },
    {
        id: '0006471',
        pmcid: 'PMC2714693',
        published: '2009-08-05',
        shortTitle: 'Sequential tool use',
        title: 'Cognitive Processes Associated with Sequential Tool Use in New Caledonian Crows',
        authors: ['Joanna H. Wimpenny', 'Alex A. S. Weir', 'Lisa Clayton', 'Christian Rutz', 'Alex Kacelnik'],
        year: 2009,
        issue: '4(8)',
        subjects: ['bio.ASZ', 'psy.ECP'],
        pages: 16,
        sections: [
            { title: 'Abstract', page: 1, top: 0.185 },
            { title: 'Introduction', page: 1, top: 0.733 },
            {
                title: 'Results and discussion',
                page: 4,
                top: 0.378,
                children: [
                    { title: 'Experiment 1', page: 4, top: 0.402 },
                    { title: 'Experiment 2', page: 6, top: 0.56, left: 0.5 },
                    { title: 'Concluding remarks', page: 10, top: 0.746 }
                ]
            },
            {
                title: 'Materials and methods',
                page: 13,
                top: 0.242,
                children: [
                    { title: 'Experiment 1', page: 13, top: 0.265 },
                    { title: 'Experiment 2', page: 14, top: 0.428 }
                ]
            },
            { title: 'References', page: 15, top: 0.878 }
        ],
        references: [],
        summary:
            'Crows used short tools to retrieve longer ones, sometimes chaining three tools to reach food. The authors examine whether simpler strategies could explain the sequence.'
    },
    {
        id: '0032904',
        pmcid: 'PMC3291480',
        published: '2012-03-01',
        shortTitle: 'Re-caching',
        title: 'Corvid Re-Caching without ‘Theory of Mind’: A Model',
        authors: ['Elske van der Vaart', 'Rineke Verbrugge', 'Charlotte K. Hemelrijk'],
        year: 2012,
        issue: '7(3)',
        subjects: ['bio.EEBS', 'math.MS'],
        pages: 8,
        sections: [
            { title: 'Abstract', page: 1, top: 0.17 },
            { title: 'Introduction', page: 1, top: 0.58 },
            {
                title: 'Results',
                page: 2,
                top: 0.844,
                children: [
                    { title: 'Watched by a conspecific', page: 2, top: 0.297, left: 0.5 },
                    { title: 'Onlooker distance and social status', page: 3, top: 0.202 }
                ]
            },
            {
                title: 'Discussion',
                page: 3,
                top: 0.243,
                left: 0.5,
                children: [
                    { title: 'Empirical predictions', page: 3, top: 0.588, left: 0.5 },
                    { title: 'The larger debate', page: 4, top: 0.241, left: 0.5 }
                ]
            },
            {
                title: 'Methods',
                page: 4,
                top: 0.576,
                left: 0.5,
                children: [
                    { title: 'Memory chunks', page: 4, top: 0.826, left: 0.5 },
                    { title: 'Model flowchart', page: 5, top: 0 },
                    { title: 'Behavioral rules', page: 5, top: 0.746, left: 0.5 }
                ]
            },
            { title: 'References', page: 7, top: 0.317 }
        ],
        references: [],
        summary:
            'A computer model reproduced the way scrub jays move hidden food after another bird has watched them. The model used memory and stress without representing the observer’s beliefs.'
    }
];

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
    if (provider === 'All providers') return true;
    return paper.sample ? paper.sample.routes.includes(provider) : provider !== 'arXiv';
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
