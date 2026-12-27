<script lang="ts">
    import {
        ArrowLeft,
        ArrowRight,
        Bookmark,
        ChevronDown,
        ChevronUp,
        Info,
        List,
        Minus,
        PanelLeft,
        Plus,
        Search,
        X
    } from '@lucide/svelte';
    import { onMount, tick, untrack } from 'svelte';
    import type { PDFDocumentProxy, PDFDocumentLoadingTask } from 'pdfjs-dist';
    import { searchPattern } from './find';
    import { openingPaper } from './papers';
    import { useWorkspace } from './workspace.svelte';
    import PassageActions from './PassageActions.svelte';
    import PdfPage from './PdfPage.svelte';

    const w = useWorkspace();
    const paper = w.paper;
    const reading = w.reading;
    const pageNumbers = Array.from({ length: paper.pages }, (_, i) => i + 1);
    const pdfUrl = '/papers/' + paper.id + '.pdf';
    const maxZoom = 3;
    const minZoom = 0.5;
    const pageRatio = 790.866 / 612.283;

    let pdf = $state.raw<PDFDocumentProxy>();
    let loadFailed = $state(false);
    let requests = $state(0);
    let reader: HTMLElement;
    let actions: PassageActions;
    let scroll = $state<HTMLDivElement>()!;
    let strip = $state<HTMLDivElement>()!;
    let width = $state(0);
    let height = $state(0);
    // Leave room to align the last sheet at the top, even when two sheets fit.
    const endSpace = $derived(Math.max(0, height - width * reading.zoom * pageRatio));
    let saved = $derived(w.saved.includes(paper.id));
    let find = $state(false);
    let searchInput = $state<HTMLInputElement>()!;
    let query = $state('');
    let pages = $state<string[]>([]);
    let revealPage = $state<number>();
    let searchFailed = $state(false);
    const pattern = $derived(searchPattern(query));
    const matches = $derived.by(() => {
        if (!pattern) {
            return [];
        }

        const phrase = new RegExp(pattern, 'iu');
        return pageNumbers.filter((number) => phrase.test(pages[number - 1] ?? ''));
    });

    onMount(() => {
        const observer = new IntersectionObserver(
            ([entry]) => {
                if (entry.isIntersecting) {
                    requests += 1;
                    observer.disconnect();
                }
            },
            { rootMargin: '140px' }
        );
        observer.observe(reader);

        return () => observer.disconnect();
    });

    $effect(() => {
        if (!requests) {
            return;
        }

        let task: PDFDocumentLoadingTask | undefined;
        let disposed = false;

        async function fetchDocument() {
            const { loadPdf } = await import('./pdf');
            if (disposed) {
                return;
            }

            task = loadPdf(paper.id);
            const document = await task.promise;

            if (!disposed) {
                pdf = document;
            }
        }

        fetchDocument().catch(() => {
            if (!disposed) {
                fail();
            }
        });

        return () => {
            disposed = true;
            void task?.destroy().catch(() => {});
        };
    });

    $effect(() => {
        if (!pdf || !find || pages.length) {
            return;
        }

        const document = pdf;
        let cancelled = false;
        import('./pdf')
            .then(({ pageTexts }) => pageTexts(document))
            .then((texts) => {
                if (!cancelled) {
                    pages = texts;
                }
            })
            .catch(() => {
                if (!cancelled) {
                    searchFailed = true;
                }
            });

        return () => {
            cancelled = true;
        };
    });

    function fail() {
        loadFailed = true;
        find = false;
    }

    function retry() {
        pdf = undefined;
        loadFailed = false;
        pages = [];
        requests += 1;
        w.focus('main');
    }

    // Only explicit jumps and layout changes move the viewport. Free scrolling updates the cursor.
    $effect(() => {
        w.jump;
        reading.zoom;
        if (!width || !height || !scroll || loadFailed) {
            return;
        }

        untrack(() => {
            const page = scroll.querySelector<HTMLElement>('[data-page="' + reading.page + '"]');
            if (page) {
                scroll.scrollTop = page.offsetTop + page.offsetHeight * reading.offset;
            }
        });
    });

    $effect(() => {
        const page = reading.page;
        if (!w.thumbnails || !height || loadFailed) {
            return;
        }

        const active = strip?.querySelector<HTMLElement>('[data-thumb="' + page + '"]');
        if (active) {
            strip.scrollTop = active.offsetTop - active.offsetHeight;
        }
    });

    function trackPage() {
        // Browsers can fire a scroll event before the resize observer restores the saved position.
        if (!scroll?.clientHeight || scroll.clientWidth !== width || scroll.clientHeight !== height) {
            return;
        }

        const sheets = scroll.querySelectorAll<HTMLElement>('[data-page]');
        const top = scroll.scrollTop;
        const bottom = top + scroll.clientHeight;
        const atEnd = scroll.scrollHeight - bottom < 2;
        let current = sheets[0];

        for (const sheet of sheets) {
            if (sheet.offsetTop <= top + 2 || atEnd) {
                current = sheet;
            }
        }

        reading.page = Number(current.dataset.page);
        reading.offset = Math.max(0, (top - current.offsetTop) / current.offsetHeight);
    }

    function zoom(amount: number) {
        const percentage = Math.round((reading.zoom + amount) * 100);
        reading.zoom = Math.min(maxZoom, Math.max(minZoom, percentage / 100));
    }

    export function hasActiveTool() {
        return find || actions.hasSelection();
    }

    async function toggleSearch() {
        find = !find;
        query = '';
        revealPage = undefined;

        if (find) {
            searchFailed = false;
            await tick();
            searchInput?.focus();
        } else {
            w.focus('main');
        }
    }

    function nextMatch(direction = 1) {
        const next =
            direction > 0
                ? (matches.find((number) => number > reading.page) ?? matches[0])
                : (matches.findLast((number) => number < reading.page) ?? matches.at(-1));

        if (next) {
            w.goTo(next, false);
            revealPage = next;
        }
    }

    async function revealMatch(mark: HTMLElement) {
        revealPage = undefined;
        await tick();
        if (!mark.isConnected) {
            return;
        }

        const bounds = scroll.getBoundingClientRect();
        const hit = mark.getBoundingClientRect();
        if (hit.bottom > bounds.bottom) {
            scroll.scrollTop += hit.top - bounds.top - bounds.height * 0.35;
        }
        if (hit.left < bounds.left || hit.right > bounds.right) {
            scroll.scrollLeft += hit.left - bounds.left - bounds.width * 0.2;
        }
    }

    function findKeys(event: KeyboardEvent) {
        if (event.key === 'Escape') {
            event.preventDefault();
            toggleSearch();
        } else if (event.key === 'Enter') {
            event.preventDefault();
            nextMatch(event.shiftKey ? -1 : 1);
        }
    }

    export function key(key: string) {
        if (actions.key(key)) {
            return true;
        }

        if (loadFailed && key === 'r') {
            retry();
            return true;
        }

        if (loadFailed && key !== 'Escape') {
            return false;
        }

        switch (key) {
            case 'ArrowLeft':
            case 'PageUp':
            case 'h':
                w.goTo(reading.page - 1);
                break;
            case 'ArrowRight':
            case 'PageDown':
            case 'l':
                w.goTo(reading.page + 1);
                break;
            case 'ArrowUp':
            case 'k':
                scroll.scrollBy(0, -64);
                break;
            case 'ArrowDown':
            case 'j':
                scroll.scrollBy(0, 64);
                break;
            case '[':
            case ']':
                scroll.scrollBy(key === '[' ? -90 : 90, 0);
                break;
            case '=':
            case '+':
                zoom(0.25);
                break;
            case '-':
                zoom(-0.25);
                break;
            case 'w':
                reading.zoom = 1;
                break;
            case '0':
                if (!width || !height) {
                    return false;
                }
                reading.zoom = Math.min(1, height / width / pageRatio);
                w.goTo(reading.page);
                break;
            case '/':
                toggleSearch();
                break;
            case 'Enter':
                reader.querySelector<HTMLButtonElement>('.toolbar button')?.focus();
                break;
            case 'Escape':
                if (find) {
                    toggleSearch();
                } else {
                    w.returnToCollection();
                }
                break;
            default:
                return false;
        }

        return true;
    }
</script>

<section class="reader" bind:this={reader} aria-label="PDF reader">
    <div class="paper-title">
        <button title={paper.title} onclick={() => w.actionFor(paper.id, 'paper')}>{paper.title}</button>
        <button
            class="save"
            aria-pressed={saved}
            aria-label={saved ? 'Remove from saved papers' : 'Save paper'}
            title={saved ? 'Remove from saved papers' : 'Save paper'}
            onclick={() => w.toggleSaved(paper.id)}
        >
            <kbd>s</kbd>
            <Bookmark size={16} fill={saved ? 'currentColor' : 'none'} />
        </button>
    </div>
    <div class="toolbar" inert={loadFailed} role="group" aria-label="PDF controls">
        <button aria-label="Sections" title="Sections" onclick={() => (w.dialog = 'sections')}>
            <List size={15} /> <span class="optional">Sections</span>
        </button>
        <div class="control-group">
            <button
                title="Previous page"
                aria-label="Previous page"
                disabled={reading.page === 1}
                onclick={() => w.goTo(reading.page - 1)}
            >
                <ArrowLeft size={15} />
            </button>
            <span class="count" aria-label={'Page ' + reading.page + ' of ' + paper.pages}>
                {reading.page}<span>/{paper.pages}</span>
            </span>
            <button
                title="Next page"
                aria-label="Next page"
                disabled={reading.page === paper.pages}
                onclick={() => w.goTo(reading.page + 1)}
            >
                <ArrowRight size={15} />
            </button>
        </div>
        <div class="control-group">
            <button
                title="Zoom out"
                aria-label="Zoom out"
                disabled={reading.zoom <= minZoom}
                onclick={() => zoom(-0.25)}
            >
                <Minus size={15} />
            </button>
            <button
                title="Fit width"
                aria-label={'Fit width — ' + Math.round(reading.zoom * 100) + '%'}
                onclick={() => (reading.zoom = 1)}
            >
                {Math.round(reading.zoom * 100)}%
            </button>
            <button
                title="Zoom in"
                aria-label="Zoom in"
                disabled={reading.zoom >= maxZoom}
                onclick={() => zoom(0.25)}
            >
                <Plus size={15} />
            </button>
        </div>
        <button title="Find in PDF" aria-label="Find in PDF" aria-pressed={find} onclick={toggleSearch}>
            <Search size={15} /> <span class="optional">Find</span>
        </button>
        <button
            class="info"
            title="Paper details"
            aria-label="Paper details"
            onclick={() => w.actionFor(paper.id, 'paper')}
        >
            <Info size={15} />
        </button>
    </div>

    {#if find}
        <div class="find">
            <input
                bind:this={searchInput}
                bind:value={query}
                maxlength="500"
                oninput={() => (revealPage = undefined)}
                onkeydown={findKeys}
                aria-label="Find text in PDF"
                placeholder="Find in PDF"
            />
            {#if searchFailed}
                <span role="alert">Search unavailable</span>
            {:else if query.trim()}
                <span role="status">
                    {pages.length
                        ? matches.length + (matches.length === 1 ? ' page' : ' pages')
                        : 'Searching…'}
                </span>
            {/if}
            <button
                aria-label="Previous matching page"
                disabled={!matches.length}
                onclick={() => nextMatch(-1)}
            >
                <ChevronUp size={16} />
            </button>
            <button aria-label="Next matching page" disabled={!matches.length} onclick={() => nextMatch()}>
                <ChevronDown size={16} />
            </button>
            <button aria-label="Close find" onclick={toggleSearch}><X size={16} /></button>
        </div>
    {/if}

    {#if loadFailed}
        <div class="failure">
            <p role="alert">Couldn’t display the PDF.</p>
            <button class="t-action" onclick={retry}>Retry</button>
            <a href={pdfUrl} target="_blank" rel="noreferrer">Open original PDF</a>
        </div>
    {:else}
        <div class="viewport">
            {#if w.thumbnails}
                <div class="rail">
                    <div>
                        Pages
                        <button
                            aria-label="Hide thumbnails"
                            title="Hide thumbnails"
                            onclick={() => (w.thumbnails = false)}
                        >
                            <X size={14} />
                        </button>
                    </div>
                    <div class="thumbnails" bind:this={strip}>
                        {#each pageNumbers as n}
                            <button
                                aria-label={'Go to page ' + n}
                                aria-current={n === reading.page ? 'page' : undefined}
                                data-thumb={n}
                                onclick={() => w.goTo(n)}
                            >
                                <PdfPage
                                    {pdf}
                                    number={n}
                                    thumbnail
                                    onerror={fail}
                                    preview={paper === openingPaper && n === 4}
                                />
                                {n}
                            </button>
                        {/each}
                    </div>
                </div>
            {:else}
                <button
                    class="open-thumbs"
                    aria-label="Show thumbnails"
                    title="Show thumbnails"
                    onclick={() => (w.thumbnails = true)}
                >
                    <PanelLeft size={15} />
                </button>
            {/if}

            <!-- svelte-ignore a11y_no_noninteractive_tabindex (The PDF scrolls independently by keyboard.) -->
            <div
                class="pdf-scroll"
                bind:this={scroll}
                onscroll={trackPage}
                bind:clientWidth={width}
                bind:clientHeight={height}
                role="region"
                aria-label={paper.shortTitle + ' PDF'}
                tabindex="0"
            >
                <div
                    class="pages"
                    style:width={reading.zoom * 100 + '%'}
                    style:padding-bottom={endSpace + 'px'}
                >
                    {#each pageNumbers as n}
                        <PdfPage
                            {pdf}
                            number={n}
                            {pattern}
                            onmatch={n === revealPage ? revealMatch : undefined}
                            annotations={reading.annotations}
                            onerror={fail}
                            preview={paper === openingPaper && n === 4}
                        />
                    {/each}
                </div>
            </div>
        </div>
    {/if}

    <div class="pane-footer">
        <PassageActions bind:this={actions} {scroll} />
    </div>
</section>

<style>
    .reader {
        display: flex;
        flex-direction: column;
        height: 100%;
        padding: 0 4px;
        container: pdf / inline-size;
    }

    .paper-title {
        display: flex;
        gap: 6px;
        align-items: flex-start;
        flex: none;
        min-height: 3.85em;
        padding: 0.55em 0.25em;
        font-weight: 600;
    }

    .paper-title > button:first-child {
        display: -webkit-box;
        flex: 1;
        overflow: hidden;
        -webkit-box-orient: vertical;
        -webkit-line-clamp: 3;
        line-clamp: 3;
        overflow-wrap: anywhere;
        text-align: center;
    }

    .save,
    .toolbar,
    .toolbar button,
    .control-group,
    .find,
    .rail > div:first-child {
        display: flex;
        align-items: center;
    }

    .save {
        flex: none;
        gap: 5px;
        justify-content: center;
        min-height: 27px;
        padding-inline: 5px;
        color: var(--meta);
    }

    .save[aria-pressed='true'] {
        color: var(--lime);
    }

    .toolbar {
        flex: none;
        justify-content: space-between;
        background: #1a1c24;
        padding-inline: 3px;
    }

    .toolbar button,
    .find button,
    .rail > div:first-child button {
        justify-content: center;
        min-width: 28px;
        min-height: 29px;
        gap: 5px;
        padding-inline: 3px;
    }

    .reader :global(svg) {
        color: var(--cyan);
        margin: auto;
        stroke-width: 2.2;
    }

    .save :global(svg) {
        color: inherit;
    }

    .count span,
    .thumbnails,
    .find span {
        color: var(--meta);
    }

    .viewport {
        display: flex;
        flex: 1;
        gap: 5px;
        min-height: 0;
        margin-top: min(2.5cqw, 16px);
    }

    .rail {
        display: flex;
        flex-direction: column;
        width: 22%;
        border-right: 1px solid var(--line);
    }

    .rail > div:first-child {
        position: relative;
        flex: none;
        justify-content: center;
        margin-bottom: 10px;
        min-height: 30px;
        font-weight: 600;
    }

    .rail > div:first-child button {
        position: absolute;
        right: 0;
    }

    .thumbnails {
        position: relative;
        overflow-y: auto;
        scrollbar-width: none;
        padding-right: 5%;
    }

    .thumbnails button {
        width: 100%;
        display: grid;
        padding: 15% 12% 2%;
        gap: 3px;
    }

    .thumbnails [aria-current] {
        background: var(--select);
        color: var(--cyan);
        font-weight: 600;
    }

    .open-thumbs {
        width: 24px;
        align-self: start;
        min-height: 32px;
    }

    .pdf-scroll {
        flex: 1;
        position: relative;
        overflow: auto;
        min-width: 0;
        scrollbar-width: thin;
        overflow-anchor: none;
    }

    .pages {
        display: flex;
        margin-inline: auto;
        flex-direction: column;
        gap: 18px;
    }

    .find {
        gap: 4px;
        padding: 4px;
        border: 1px solid var(--cyan);
    }

    .find input {
        flex: 1;
        color: var(--text);
        padding: 4px;
    }

    .failure {
        display: flex;
        flex: 1;
        flex-direction: column;
        justify-content: center;
        align-items: center;
        gap: 20px;
    }

    .failure a {
        color: var(--cyan);
    }

    @container pdf (max-width: 475px) {
        .rail,
        .open-thumbs,
        .optional,
        .save kbd {
            display: none;
        }

        .toolbar {
            padding-inline: 0;
        }
    }

    @container pdf (max-width: 345px) {
        .toolbar .info {
            display: none;
        }

        .toolbar button {
            min-width: 26px;
        }
    }

    @media (pointer: coarse) {
        .toolbar button,
        .find button,
        .save {
            min-height: 40px;
            min-width: 34px;
        }

        .find input {
            font-size: 16px;
        }
    }

    @media (max-height: 540px) and (orientation: landscape) {
        :global(.expanded) .paper-title {
            min-height: 0;
            padding: 0;
            align-items: center;
        }

        :global(.expanded) .paper-title > button:first-child {
            -webkit-line-clamp: 1;
            line-clamp: 1;
        }

        :global(.expanded) .viewport {
            margin-top: 2px;
        }

        :global(.expanded) .save,
        :global(.expanded) .toolbar button,
        :global(.expanded) .find button {
            min-height: 32px;
        }
    }
</style>
