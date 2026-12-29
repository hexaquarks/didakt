import { openingPaper, paperById } from './papers';

export const cognition = [openingPaper.id, '0006368'];
export const memory = ['0009345', '0032904', 'sample-bio.ASZ-4', 'sample-psy.ECP-2'];
export const methods = [
    'sample-cs.LG-4',
    'sample-cs.LG-2',
    'sample-math.MS-3',
    'sample-psy.ECP-3',
    'sample-bio.ASZ-1',
    'sample-psy.ECP-0'
];
export const savedIds = [
    openingPaper.id,
    '0009345',
    '0006368',
    '0006471',
    '0032904',
    ...memory.slice(2),
    ...methods
];
export const seededNotes: Record<string, string> = {
    '0009345':
        '# Looking below the perch\n\nCompare the birds that could see the food rise with those that could not. Look at the apparatus on p. 2 before coding the trials.',
    '0032904':
        '# Competing explanations\n\nThe model reproduces re-caching without attributing beliefs to the observer. Record the distance between the birds and the cache.',
    '0006471':
        '# Order matters\n\nSeparate first attempts from trials after training. Compare the short and long tools on p. 3.',
    [memory[2]]:
        '# Coding sheet\n\nUse one row per paper. Mark missing details separately from negative findings. See p. 2.',
    [memory[3]]:
        '# Spacing\n\nCompare the interval between sessions with the delay before recall. Check how the reviewers counted each paper.',
    [methods[0]]:
        '# Label quality\n\nKeep original labels alongside corrections. Record the two readers’ decisions before resolving disagreements.',
    [methods[2]]:
        '# Seasonal effects\n\nCompare weekdays and weekends separately. Check whether the reports use the same definition of a trip.'
};

export interface LibraryEvent {
    action: string;
    time: string;
    timestamp: number;
    title: string;
    paperId?: string;
    subject?: string;
}

export function activityEntry(
    action: string,
    paperId?: string,
    minutesAgo = 0,
    subject?: string
): LibraryEvent {
    const timestamp = Date.now() - minutesAgo * 60_000;
    return {
        timestamp,
        action,
        paperId,
        subject,
        title: paperId ? paperById(paperId).title : (subject ?? ''),
        time: new Date(timestamp).toISOString().slice(0, 16).replace('T', ' ')
    };
}

export function initialHistory() {
    const entries = [
        activityEntry('Opened', openingPaper.id, 4),
        activityEntry('Queued', '0006368', 19),
        activityEntry('Queued', '0009345', 31)
    ];
    for (const [index, id] of savedIds.entries()) {
        const age = 86 + index * 647;
        if (seededNotes[id]) entries.push(activityEntry('Edited note', id, age));
        entries.push(activityEntry('Opened', id, age + 8), activityEntry('Saved', id, age + 12));
    }
    return entries;
}
