<script lang="ts">
    import type { PDFDocumentProxy } from 'pdfjs-dist';
    import { markMatches } from './find';
    import { inks, underlineInks, type Annotation } from './highlights';
    import { onMount } from 'svelte';

    interface Props {
        pdf?: PDFDocumentProxy;
        number: number;
        thumbnail?: boolean;
        pattern?: string;
        preview?: boolean;
        annotations?: Annotation[];
        onerror: () => void;
        matchIndex?: number;
        onmatch?: (mark: HTMLElement) => void;
    }

    let {
        pdf,
        number,
        thumbnail = false,
        pattern = '',
        matchIndex,
        preview = false,
        annotations = [],
        onerror,
        onmatch
    }: Props = $props();
    let frame: HTMLDivElement;
    let sheet: HTMLDivElement;
    let visible = $state(false);
    let width = $state(0);
    let paintedLayers = $state.raw<HTMLElement[]>();

    onMount(() => {
        const observer = new IntersectionObserver(
            ([entry]) => {
                visible = entry.isIntersecting;
            },
            {
                root: frame.closest('.pdf-scroll, .thumbnails'),
                rootMargin: thumbnail ? '100px' : '500px'
            }
        );
        observer.observe(frame);

        return () => observer.disconnect();
    });

    $effect(() => {
        if (!visible || !width || !pdf) {
            paintedLayers = undefined;
            sheet.replaceChildren();
            return;
        }

        const document = pdf;
        const targetWidth = width;
        const controller = new AbortController();
        const { signal } = controller;

        async function paint() {
            const { drawPage } = await import('./pdf');
            const layers = await drawPage(document, number, targetWidth, thumbnail, signal);

            if (!signal.aborted) {
                sheet.replaceChildren(...layers);
                paintedLayers = layers;
            }
        }

        paint().catch(() => {
            if (!signal.aborted) {
                onerror();
            }
        });

        return () => controller.abort();
    });

    $effect(() => {
        if (paintedLayers && !thumbnail) {
            markMatches(sheet, pattern);
        }
    });

    $effect(() => {
        if (!paintedLayers || thumbnail) return;
        // A phrase can span multiple text elements. All its fragments share a match number.
        pattern;
        sheet.querySelectorAll('.current-hit').forEach((node) => node.classList.remove('current-hit'));
        if (matchIndex === undefined) return;
        const fragments = sheet.querySelectorAll<HTMLElement>('mark.found[data-match="' + matchIndex + '"]');
        fragments.forEach((node) => node.classList.add('current-hit'));
        if (fragments.length) onmatch?.(fragments[0]);
    });
</script>

<div
    class="pdf-page"
    bind:this={frame}
    bind:clientWidth={width}
    role={thumbnail ? undefined : 'group'}
    aria-label={thumbnail ? undefined : 'Page ' + number}
    data-page={number}
    data-rendered={Boolean(paintedLayers)}
>
    {#if preview && !paintedLayers}
        <img
            src="/papers/water.webp"
            alt="Figure 1. The six water displacement tests"
            width="828"
            height="1070"
        />
    {/if}
    <div class="sheet" bind:this={sheet}></div>
    {#each annotations as mark}
        {#each mark.fragments.find((part) => part.page === number)?.regions ?? [] as box}
            <span
                class={mark.underline ? 'underline' : 'highlight'}
                aria-hidden="true"
                style:background={(mark.underline ? underlineInks : inks)[mark.color]}
                style:bottom={(1 - box.top - box.height) * 100 + '%'}
                style:left={box.left * 100 + '%'}
                style:width={box.width * 100 + '%'}
                style:height={box.height * (mark.underline ? 10 : 100) + '%'}
            >
            </span>
        {/each}
    {/each}
</div>

<style>
    .pdf-page {
        position: relative;
        flex: none;
        width: 100%;
        aspect-ratio: 612.283 / 790.866;
        color: #080808;
        background: #fff;
        overflow: clip;
        contain: layout paint;
    }

    .highlight,
    .underline {
        position: absolute;
        pointer-events: none;
        mix-blend-mode: multiply;
    }

    .highlight {
        opacity: 0.6;
    }

    /* Keep key terms visible under a later highlight. */
    .underline {
        z-index: 1;
        min-height: 2px;
    }

    .sheet,
    img,
    .sheet :global(canvas) {
        position: absolute;
        inset: 0;
        width: 100%;
        height: 100%;
    }

    .sheet :global(.pdf-text) {
        position: absolute;
        inset: 0;
        line-height: 1;
        text-align: left;
        transform-origin: 0 0;
        forced-color-adjust: none;
        text-size-adjust: none;
        --min-font-size: 1;
    }

    .sheet :global(.pdf-text :is(span, br)) {
        position: absolute;
        white-space: pre;
        color: transparent;
        cursor: text;
        user-select: text;
        transform-origin: 0 0;
        font-size: calc(var(--total-scale-factor) * var(--min-font-size) * var(--font-height, 0px));
        transform: rotate(var(--rotate, 0deg)) scaleX(var(--scale-x, 1)) scale(calc(1 / var(--min-font-size)));
    }

    .sheet :global(.pdf-text .markedContent) {
        display: contents;
    }

    .sheet :global(.pdf-text .found) {
        color: transparent;
        background: #ffdc286b;
    }

    .sheet :global(.pdf-text .current-hit) {
        background: #ff93008f;
        outline: 1px solid #b06700;
    }

    .sheet :global(.pdf-text span::selection) {
        color: transparent;
        background: #22a9f754;
    }
</style>
