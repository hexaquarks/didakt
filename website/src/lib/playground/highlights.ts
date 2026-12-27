export const inks = {
    Yellow: '#ffdc42',
    Green: '#77e892',
    Pink: '#ff9bb7',
    Purple: '#ba9aff'
};

export type Ink = keyof typeof inks;

interface Region {
    left: number;
    top: number;
    width: number;
    height: number;
}

interface Fragment {
    page: number;
    regions: Region[];
}

export interface Passage {
    text: string;
    fragments: Fragment[];
}

export interface Annotation extends Passage {
    color: Ink;
}

// Like Didakt's PDF annotations, each box is a fraction of a page at any zoom.
function selectedRegions(layer: HTMLElement, selection: Range) {
    const bounds = layer.getBoundingClientRect();
    const nodes = document.createTreeWalker(layer, NodeFilter.SHOW_TEXT);
    const regions: Region[] = [];
    const range = document.createRange();

    for (let node = nodes.nextNode(); node; node = nodes.nextNode()) {
        if (!selection.intersectsNode(node) || !node.textContent?.trim()) {
            continue;
        }

        range.selectNodeContents(node);
        if (node === selection.startContainer) {
            range.setStart(node, selection.startOffset);
        }
        if (node === selection.endContainer) {
            range.setEnd(node, selection.endOffset);
        }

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

    return regions;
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

        const regions = selectedRegions(layer, range);
        if (regions.length) {
            const page = Number(layer.closest<HTMLElement>('[data-page]')?.dataset.page);
            fragments.push({ page, regions });
        }
    }

    if (fragments.length) {
        return { fragments, text };
    }
}

function overlaps(a: Region, b: Region) {
    const onSameLine = Math.abs(a.top - b.top) < Math.max(a.height, b.height) / 2;
    return onSameLine && a.left < b.left + b.width && b.left < a.left + a.width;
}

export function intersects(mark: Annotation, passage: Passage) {
    return mark.fragments.some((fragment) => {
        const selected = passage.fragments.find((other) => other.page === fragment.page);
        return selected && fragment.regions.some((a) => selected.regions.some((b) => overlaps(a, b)));
    });
}
