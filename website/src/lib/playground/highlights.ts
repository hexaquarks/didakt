export const inks = {
    Yellow: '#ffdc42',
    Green: '#77e892',
    Pink: '#ff9bb7',
    Purple: '#ba9aff'
};

export type Ink = keyof typeof inks;

// Highlight colors are too pale for a thin line on white paper.
export const underlineInks: Record<Ink, string> = {
    Yellow: '#cc8e00',
    Green: '#188a3e',
    Pink: '#d6286e',
    Purple: '#7e3ecc'
};

interface Region {
    left: number;
    top: number;
    width: number;
    height: number;
}

interface Fragment {
    page: number;
    start: number;
    end: number;
    regions: Region[];
}

export interface Passage {
    text: string;
    fragments: Fragment[];
}

export interface Annotation extends Passage {
    color: Ink;
    underline: boolean;
}

// Like Didakt's PDF annotations, each box is a fraction of a page at any zoom.
function selectedFragment(layer: HTMLElement, selection: Range): Fragment | undefined {
    const bounds = layer.getBoundingClientRect();
    const nodes = document.createTreeWalker(layer, NodeFilter.SHOW_TEXT);
    const regions: Region[] = [];
    const range = document.createRange();

    // Offsets identify a passage even if the page is resized or search splits a text node.
    let position = 0;
    let start: number | undefined;
    let end = 0;

    for (let node = nodes.nextNode(); node; node = nodes.nextNode()) {
        const text = node.textContent ?? '';
        const nodeStart = position;
        position += text.length;

        if (!selection.intersectsNode(node) || !text.trim()) {
            continue;
        }

        range.selectNodeContents(node);
        if (node === selection.startContainer) {
            range.setStart(node, selection.startOffset);
        }
        if (node === selection.endContainer) {
            range.setEnd(node, selection.endOffset);
        }

        if (range.collapsed) {
            continue;
        }

        start ??= nodeStart + range.startOffset;
        end = nodeStart + range.endOffset;

        for (const rect of range.getClientRects()) {
            if (rect.width && rect.height) {
                regions.push({
                    left: (rect.left - bounds.left) / bounds.width,
                    top: (rect.top - bounds.top) / bounds.height,
                    width: rect.width / bounds.width,
                    height: rect.height / bounds.height
                });
            }
        }
    }

    if (regions.length && start !== undefined) {
        const page = Number(layer.closest<HTMLElement>('[data-page]')?.dataset.page);
        return { page, start, end, regions };
    }
}

export function selectedPassage(reader: HTMLElement): Passage | undefined {
    const selection = document.getSelection();
    if (!selection?.rangeCount || selection.isCollapsed) {
        return;
    }

    const range = selection.getRangeAt(0);
    if (!reader.contains(range.commonAncestorContainer)) {
        return;
    }

    const text = selection.toString().trim().replace(/\s+/g, ' ');
    if (!text) {
        return;
    }

    const fragments: Fragment[] = [];

    for (const layer of reader.querySelectorAll<HTMLElement>('.pdf-text')) {
        if (!range.intersectsNode(layer)) {
            continue;
        }

        const fragment = selectedFragment(layer, range);
        if (fragment) {
            fragments.push(fragment);
        }
    }

    if (fragments.length) {
        return { fragments, text };
    }
}

export function samePassage(mark: Annotation, passage: Passage) {
    if (mark.fragments.length !== passage.fragments.length) {
        return false;
    }

    return mark.fragments.every(({ page, start, end }, index) => {
        const selected = passage.fragments[index];
        return selected.page === page && selected.start === start && selected.end === end;
    });
}

export function intersects(mark: Annotation, passage: Passage) {
    return mark.fragments.some(({ page, start, end }) => {
        const selected = passage.fragments.find((other) => other.page === page);
        return selected && start < selected.end && selected.start < end;
    });
}
