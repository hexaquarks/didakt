// PDF.js can put every word of a phrase in a separate positioned span.
export function searchPattern(query: string) {
    const phrase = query.trim();
    if (!phrase) {
        return '';
    }

    const words = phrase.split(/\s+/).map(RegExp.escape);
    return words.join('\\s+');
}

function highlight(text: string, ordinal: number) {
    const mark = document.createElement('mark');
    mark.className = 'found';
    mark.dataset.match = String(ordinal);
    mark.textContent = text;
    return mark;
}

export function markMatches(sheet: HTMLElement, pattern: string) {
    for (const span of sheet.querySelectorAll('.pdf-text span:has(> mark.found)')) {
        span.replaceChildren(span.textContent ?? '');
    }

    if (!pattern) {
        return;
    }

    const spans = sheet.querySelectorAll('.pdf-text span:not(.markedContent)');
    const text = Array.from(spans, (span) => span.textContent).join(' ');
    const matches = text.matchAll(new RegExp(pattern, 'giu'));
    let match = matches.next().value;
    let offset = 0;
    let ordinal = 0;

    // Keep each fragment in its original span so the PDF transform still positions it.
    for (const span of spans) {
        if (!match) {
            break;
        }

        const end = offset + (span.textContent?.length ?? 0);
        const parts: (string | HTMLElement)[] = [];
        let cursor = offset;

        while (match && match.index < end) {
            const start = Math.max(offset, match.index);
            const limit = match.index + match[0].length;
            parts.push(
                text.slice(cursor, start),
                highlight(text.slice(start, Math.min(limit, end)), ordinal)
            );
            cursor = Math.min(limit, end);

            if (limit > end) {
                break;
            }
            ordinal++;
            match = matches.next().value;
        }

        if (parts.length) {
            span.replaceChildren(...parts, text.slice(cursor, end));
        }
        offset = end + 1;
    }
}
