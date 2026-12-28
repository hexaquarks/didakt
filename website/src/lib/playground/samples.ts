import { ordered } from './catalog';
import type { Paper } from './papers';
import topics from './topics.json';

const names = [
    'Ada Lin',
    'Mei Santos',
    'Theo Laurent',
    'Amal Shah',
    'Inés Vega',
    'Nora Quinn',
    'Arun Park',
    'Ben Ito',
    'Ravi Ellis',
    'Frida Bell',
    'Leila Walker',
    'Sam Dubois',
    'Cora Weiss',
    'Mira Reed',
    'Zoe Vidal',
    'Jia Brooks',
    'Luca Klein',
    'Omar James'
];
const phrases: Record<string, string> = topics;
const day = 86_400_000;
const today = Date.now();

export function dateAgo(days: number) {
    return new Date(today - day * days).toISOString().slice(0, 10);
}

function variants(topic: string, count: number) {
    return [
        [
            `How researchers measure ${topic}`,
            'Measurement',
            'report the unit of measurement',
            'Definitions differ even between papers that use the same term.'
        ],
        [
            `Finding the missing records in studies of ${topic}`,
            'Missing records',
            'explain which records they excluded',
            'The report may omit an exclusion even when the team recorded it.'
        ],
        [
            `Can a second reader reproduce the coding of ${topic}?`,
            'Reader agreement',
            'include a complete coding example',
            'A worked example only tests one interpretation of the coding rules.'
        ],
        [
            `A replication checklist for ${topic}`,
            'Replication',
            'provide enough detail to repeat the analysis',
            'We checked reporting. We did not repeat the original analysis.'
        ],
        [
            `From abstracts to full texts: ${topic} in ${count} papers`,
            'Abstracts',
            'name a limitation in the abstract',
            'Some limitations only make sense after reading the methods.'
        ],
        [
            `Shared datasets and repeated observations in research on ${topic}`,
            'Data reuse',
            'identify the source of every observation',
            'Two records can refer to the same observation under different names.'
        ],
        [
            `A decade of changing terminology for ${topic}`,
            'Terminology',
            'define the key terms on first use',
            'Our search omits earlier terms that fell out of use.'
        ],
        [
            `Beyond the published figures: access to data on ${topic}`,
            'Data access',
            'link to an archived dataset',
            'An archive link alone does not establish that the files are complete.'
        ]
    ];
}

// These fixtures describe fictional literature reviews. They have no DOI or provider identifier.
export function makeSamples(): Paper[] {
    return ordered.flatMap(({ code, name, routes }, index) => {
        const topic = phrases[code] ?? name;
        const studies: Paper[] = [];
        for (const [i, age] of [24, 12, 5, 2, 0].entries()) {
            const seed = index * 31 + i * 7;
            const count = 35 + (seed % 78);
            const found = Math.round(count * (0.32 + (seed % 54) / 100));
            const [title, shortTitle, criterion, limitation] = variants(topic, count)[seed % 8];
            const published = dateAgo(age + (i === 4 ? 0 : index % 2));
            const id = `sample-${code}-${i}`;
            studies.push({
                id,
                title,
                published,
                shortTitle,
                pmcid: 'Sample ' + code + '-' + (i + 1),
                year: Number(published.slice(0, 4)),
                issue: '',
                subjects: [code],
                pages: 2,
                authors: [names[seed % names.length], names[(seed + 5) % names.length]],
                references: studies.slice(-2).map((entry) => entry.id),
                summary: `We checked ${count} reports on ${topic}. Of these, ${found} papers ${criterion}. ${limitation}`,
                sample: { routes, count, found, limitation, criterion, topic },
                sections: [
                    { title: 'Abstract', page: 1, top: 0 },
                    { title: 'Methods', page: 1, top: 0.47 },
                    { title: 'Results', page: 2, top: 0 },
                    { title: 'Limitations', page: 2, top: 0.47 }
                ]
            });
        }
        return studies;
    });
}
