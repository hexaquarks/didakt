import type { Annotation, Ink } from './highlights';
import type { Destination, Section } from './papers';

export interface Row extends Destination {
    title: string;
    number?: string;
    parent?: string;
    expandable?: boolean;
    color?: Ink;
    underline?: boolean;
}

export function outline(sections: Section[], parent?: string): Row[] {
    return sections.flatMap(({ children, ...section }, index) => {
        const number = parent ? parent + '.' + (index + 1) : String(index + 1);
        const row = { ...section, number, parent, expandable: !!children };

        return children ? [row, ...outline(children, number)] : [row];
    });
}

export function visibleSections(rows: Row[], folded: string[], filter: string) {
    const query = filter.trim().toLowerCase();
    if (query) {
        return rows.filter((row) => row.title.toLowerCase().includes(query));
    }

    return rows.filter((row) => !row.parent || !folded.includes(row.parent));
}

export function highlights(annotations: Annotation[]): Row[] {
    return annotations
        .map(({ text, color, underline, fragments }) => {
            const { page, regions } = fragments[0];
            const { top, left } = regions[0];
            return {
                title: text,
                color,
                underline,
                page,
                top: Math.max(0, top - 0.06),
                left: Math.max(0, left - 0.05)
            };
        })
        .sort((a, b) => a.page - b.page || a.top - b.top);
}

// On two-column pages the most recent heading by height can differ from the last one in the list.
export function currentRow(rows: Row[], page: number, offset: number) {
    let current: Row | undefined;
    for (const row of rows) {
        if (row.page > page || (row.page === page && row.top > offset + 0.004)) {
            continue;
        }

        if (!current || row.page > current.page || (row.page === current.page && row.top > current.top)) {
            current = row;
        }
    }
    return current;
}
