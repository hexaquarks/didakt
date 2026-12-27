export const subjects = {
    'bio.ASZ': 'Animal Science and Zoology',
    'psy.ECP': 'Experimental and Cognitive Psychology',
    'bio.EEBS': 'Ecology, Evolution, Behavior and Systematics',
    'math.MS': 'Modeling and Simulation'
};

export type Subject = keyof typeof subjects;

export interface Paper {
    id: string;
    shortTitle: string;
    title: string;
    authors: string[];
    year: number;
    issue: string;
    subjects: Subject[];
    pages: number;
    sections: [string, number][];
    references: string[];
    summary: string;
}

export const papers: Paper[] = [
    {
        id: '0092895',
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
            ['Abstract and introduction', 1],
            ['Methods', 3],
            ['The six experiments', 4],
            ['Results', 4],
            ['Discussion', 5],
            ['References', 8]
        ],
        references: ['0009345'],
        summary:
            'Crows dropped stones into water to reach a floating reward. They chose water over sand and sinking objects over floating ones. A hidden connection between tubes stumped them.'
    },
    {
        id: '0103049',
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
            ['Abstract and introduction', 1],
            ['Methods', 2],
            ['Test apparatus', 3],
            ['Results', 5],
            ['Discussion', 7],
            ['References', 9]
        ],
        references: ['0092895', '0009345'],
        summary:
            'A follow-up study changed the water tubes and the number of stones available. One crow solved the colored U-tube task, but the experiment left open how she chose the right tube.'
    },
    {
        id: '0009345',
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
            ['Abstract and introduction', 1],
            ['Materials and methods', 2],
            ['Results', 4],
            ['Performance graphs', 5],
            ['Discussion', 6],
            ['References', 7]
        ],
        references: [],
        summary:
            'Pulling food up on a string got harder when crows could no longer see it rise. A mirror let two inexperienced birds perform as well as the practiced group.'
    },
    {
        id: '0006368',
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
            ['Abstract and introduction', 1],
            ['Materials and methods', 2],
            ['Tube designs', 3],
            ['Results', 5],
            ['Discussion', 8],
            ['References', 11]
        ],
        references: [],
        summary:
            'Keas found the baited tube more often. Ravens more often chose it by exclusion, using the empty tube as evidence for where the food must be.'
    },
    {
        id: '0006471',
        shortTitle: 'Sequential tool use',
        title: 'Cognitive Processes Associated with Sequential Tool Use in New Caledonian Crows',
        authors: ['Joanna H. Wimpenny', 'Alex A. S. Weir', 'Lisa Clayton', 'Christian Rutz', 'Alex Kacelnik'],
        year: 2009,
        issue: '4(8)',
        subjects: ['bio.ASZ', 'psy.ECP'],
        pages: 16,
        sections: [
            ['Abstract and introduction', 1],
            ['Experiment 1', 4],
            ['Experiment 2', 6],
            ['Discussion', 10],
            ['Materials and methods', 13],
            ['References', 15]
        ],
        references: [],
        summary:
            'Crows used short tools to retrieve longer ones, sometimes chaining three tools to reach food. The authors examine whether simpler strategies could explain the sequence.'
    },
    {
        id: '0032904',
        shortTitle: 'Re-caching',
        title: 'Corvid Re-Caching without ‘Theory of Mind’: A Model',
        authors: ['Elske van der Vaart', 'Rineke Verbrugge', 'Charlotte K. Hemelrijk'],
        year: 2012,
        issue: '7(3)',
        subjects: ['bio.EEBS', 'math.MS'],
        pages: 8,
        sections: [
            ['Abstract and introduction', 1],
            ['Results', 2],
            ['Discussion', 3],
            ['Methods', 4],
            ['Model diagram', 5],
            ['References', 7]
        ],
        references: [],
        summary:
            'A computer model reproduced the way scrub jays move hidden food after another bird has watched them. The model used memory and stress without representing the observer’s beliefs.'
    }
];

export const openingPaper = papers[0];

export function paperById(id: string) {
    const paper = papers.find((entry) => entry.id === id);

    if (!paper) {
        throw new Error('Unknown paper in the sample library');
    }

    return paper;
}

export function doi(paper: Paper) {
    return '10.1371/journal.pone.' + paper.id;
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
    const terms = query.trim().toLowerCase().replaceAll("'", '’').split(/\s+/);
    const text = [paper.title, ...paper.authors, doi(paper), paper.year, paper.summary, paper.shortTitle]
        .join(' ')
        .toLowerCase();

    return terms.every((word) => text.includes(word));
}
