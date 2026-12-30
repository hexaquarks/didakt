<script lang="ts">
    import {
        ArrowLeft,
        ArrowRight,
        Bookmark,
        ChevronDown,
        ChevronUp,
        ChevronsLeft,
        Info,
        Minus,
        PanelLeft,
        Plus,
        Search,
        Undo2,
        Redo2,
        X
    } from '@lucide/svelte';
    import { onMount, tick, untrack } from 'svelte';
    import type { PDFDocumentProxy, PDFDocumentLoadingTask } from 'pdfjs-dist';
    import { searchPattern } from './find';
    import { openingPaper } from './papers';
    import { useWorkspace, type DrawerTab } from './workspace.svelte';
    import Drawer from './Drawer.svelte';
    import PassageActions from './PassageActions.svelte';
    import PdfPage from './PdfPage.svelte';

    let { sidebarShown }: { sidebarShown: boolean } = $props();
    const w = useWorkspace();
    const paper = w.paper;
    const reading = w.reading;

    $effect(() => {
        const page = reading.page;
        if (!reading.viewed.includes(page)) {
            reading.viewed.push(page);
        }
    });
    const pageNumbers = Array.from({ length: paper.pages }, (_, i) => i + 1);
    const pdfUrl = '/papers/' + paper.id + '.pdf';
    const maxZoom = 3;
    const pageRatio = 790.866 / 612.283;

    let pdf = $state.raw<PDFDocumentProxy>();
    let failure = $state<'unavailable' | 'retry'>();
    const loadFailed = $derived(failure !== undefined);
    let requests = $state(0);
    let reader: HTMLElement;
    let actions: PassageActions;
    let drawer = $state<Drawer>();
    let toolbarHeight = $state(29);
    let scroll = $state<HTMLDivElement>()!;
    let strip = $state<HTMLDivElement>()!;
    let width = $state(0);
    let height = $state(0);
    const minZoom = $derived(width && height ? Math.min(1, height / width / pageRatio) : 0.5);
    // Leave room to align the last sheet at the top, even when two sheets fit.
    const lastAnchor = $derived.by(() => {
        w.jump;
        return untrack(() => (reading.page === paper.pages ? reading.offset : 0));
    });
    const endSpace = $derived(Math.max(0, height - width * reading.zoom * pageRatio * (1 - lastAnchor)));
    let saved = $derived(w.saved.includes(paper.id));
    let find = $state(false);
    let searchInput = $state<HTMLInputElement>()!;
    let query = $state('');
    let submitted = $state('');
    let editingFind = $state(false);
    let toolbarMode = false;
    let pages = $state<string[]>([]);
    let revealPage = $state<number>();
    let activeHit = $state(-1);
    let searchFailed = $state(false);
    const pattern = $derived(searchPattern(query));
    const matches = $derived.by(() => {
        if (!pattern) {
            return [];
        }

        const phrase = new RegExp(pattern, 'giu');
        return pageNumbers.flatMap((page) =>
            Array.from((pages[page - 1] ?? '').matchAll(phrase), (_, index) => ({ page, index }))
        );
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
            const data = paper.sample ? await (await import('./sample-pdf')).samplePdf(paper) : undefined;
            if (disposed) {
                return;
            }

            task = loadPdf(paper.id, data);
            const document = await task.promise;

            if (!disposed) {
                pdf = document;
            }
        }

        fetchDocument().catch((error: unknown) => {
            if (!disposed) {
                fail(error);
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
                    if (submitted && !editingFind) nextMatch(1, true);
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

    function fail(error?: unknown) {
        const status = error instanceof Error && 'status' in error ? error.status : undefined;
        const unavailable =
            status === 404 ||
            status === 410 ||
            (error instanceof Error && error.name === 'InvalidPDFException');

        failure = unavailable ? 'unavailable' : 'retry';
        reading.drawer = undefined;
        activeHit = -1;
        find = false;
    }

    function retry() {
        pdf = undefined;
        failure = undefined;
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
                scroll.scrollLeft = page.offsetWidth * reading.left;
                trackPage();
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
        reading.left = scroll.scrollLeft / current.offsetWidth;
    }

    function zoom(amount: number) {
        const percentage = Math.round((reading.zoom + amount) * 100);
        reading.zoom = Math.min(maxZoom, Math.max(minZoom, percentage / 100));
    }

    export function hasActiveTool() {
        return find || w.drawerOpen || actions.hasSelection();
    }

    function closeDrawer() {
        reading.drawer = undefined;
        w.focus('main');
    }

    async function toggleDrawer(tab: DrawerTab) {
        if (reading.drawer === tab) {
            closeDrawer();
            return;
        }

        clearSearch();
        revealPage = undefined;
        reading.drawer = tab;
        await tick();
        drawer?.focusCurrent();
    }

    function clearSearch() {
        find = false;
        editingFind = false;
        submitted = '';
        query = '';
        revealPage = undefined;
    }

    function closeSearch() {
        clearSearch();
        w.focus('main');
    }

    function cancelEdit() {
        if (!submitted) {
            closeSearch();
            return;
        }

        query = submitted;
        editingFind = false;
        w.focus('main');
    }

    async function editSearch() {
        reading.drawer = undefined;
        searchFailed = false;
        find = true;
        editingFind = true;
        await tick();
        searchInput?.focus();
    }

    function submitSearch() {
        if (!query.trim()) {
            closeSearch();
            return;
        }

        submitted = query;
        editingFind = false;
        w.focus('main');
        nextMatch(1, true);
    }

    export function searchShortcut(forward: boolean) {
        if (!submitted || editingFind) {
            return false;
        }

        nextMatch(forward ? 1 : -1);
        return true;
    }

    function nextMatch(direction = 1, first = false) {
        if (!matches.length) {
            activeHit = -1;
            return;
        }

        if (editingFind) {
            submitted = query;
            editingFind = false;
            first = true;
            w.focus('main');
        }

        if (first || activeHit < 0) {
            const start = matches.findIndex((hit) => hit.page >= reading.page);
            activeHit = start === -1 ? 0 : start;
        } else {
            activeHit = (activeHit + direction + matches.length) % matches.length;
        }

        const hit = matches[activeHit];
        if (reading.page !== hit.page) w.goTo(hit.page, false);
        revealPage = hit.page;
    }

    async function revealMatch(mark: HTMLElement) {
        revealPage = undefined;
        await tick();
        if (!mark.isConnected) {
            return;
        }

        const bounds = scroll.getBoundingClientRect();
        const hit = mark.getBoundingClientRect();
        if (hit.top < bounds.top || hit.bottom > bounds.bottom) {
            scroll.scrollTop += hit.top - bounds.top - bounds.height * 0.35;
        }
        if (hit.left < bounds.left || hit.right > bounds.right) {
            scroll.scrollLeft += hit.left - bounds.left - bounds.width * 0.2;
        }
    }

    function findKeys(event: KeyboardEvent) {
        if (event.key === 'Escape') {
            event.preventDefault();
            cancelEdit();
        } else if (event.key === 'Enter') {
            event.preventDefault();
            submitSearch();
        }
    }

    export function focusDrawer() {
        drawer?.focusCurrent();
    }

    function toolbarKey(key: string, shift: boolean) {
        const current = document.activeElement;
        if (!(current instanceof HTMLButtonElement) || !current.closest('.toolbar')) {
            return false;
        }

        if (key === 'Escape') {
            toolbarMode = false;
            w.focus('main');
            return true;
        }

        const tab = key === 'Tab' && toolbarMode;
        if (!tab && key !== 'ArrowRight' && key !== 'ArrowLeft') {
            return false;
        }

        const controls = Array.from(
            reader.querySelectorAll<HTMLButtonElement>('.toolbar button:enabled')
        ).filter((control) => control.offsetWidth > 0);
        const step = key === 'ArrowRight' || (tab && !shift) ? 1 : -1;
        const index = (controls.indexOf(current) + step + controls.length) % controls.length;
        controls[index]?.focus({ preventScroll: true });
        return true;
    }

    export function key(key: string, shift = false) {
        if (actions.key(key)) {
            return true;
        }

        if (failure === 'retry' && key === 'r') {
            retry();
            return true;
        }

        if (failure === 'unavailable' && key === 'i' && paper.summary) {
            w.actionFor(paper.id, 'paper');
            return true;
        }

        if (loadFailed && key !== 'Escape') {
            return false;
        }

        if (drawer?.key(key) || toolbarKey(key, shift)) {
            return true;
        }

        switch (key) {
            case 't':
            case 'A':
                toggleDrawer(key === 't' ? 'Sections' : 'Annotations');
                break;
            case 'p':
                closeDrawer();
                w.thumbnails = !w.thumbnails;
                break;
            case '?':
                w.dialog = 'shortcuts';
                break;
            case 'i':
                w.actionFor(paper.id, 'paper');
                break;
            case 'b':
            case 'f':
                w.traverse(key === 'b' ? 'back' : 'forward');
                break;
            case 'ArrowLeft':
            case 'PageUp':
            case 'h':
                w.turnPage(reading.page - 1);
                break;
            case 'ArrowRight':
            case 'PageDown':
            case 'l':
                w.turnPage(reading.page + 1);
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
                zoom(0.1);
                break;
            case '-':
                zoom(-0.1);
                break;
            case 'w':
                reading.zoom = 1;
                w.turnPage(reading.page);
                break;
            case '0':
                if (!width || !height) {
                    return false;
                }
                reading.zoom = Math.min(1, height / width / pageRatio);
                w.turnPage(reading.page);
                break;
            case 'n':
            case 'N':
                return searchShortcut(key === 'n');
            case '/':
                editSearch();
                break;
            case 'Enter':
                toolbarMode = true;
                reader.querySelector<HTMLButtonElement>('.toolbar button')?.focus();
                break;
            case 'Escape':
                if (editingFind) {
                    cancelEdit();
                } else if (find) {
                    closeSearch();
                } else if (w.drawerOpen) {
                    closeDrawer();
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

<section
    class="reader"
    bind:this={reader}
    style:--toolbar-height={toolbarHeight + 'px'}
    aria-label="PDF reader"
>
    <div class="paper-title">
        <button title={paper.title} onclick={() => w.actionFor(paper.id, 'paper')}>
            {paper.sample ? 'Sample — ' : ''}{paper.title}
        </button>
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
    <div
        class="toolbar"
        bind:offsetHeight={toolbarHeight}
        inert={loadFailed}
        role="group"
        aria-label="PDF controls"
    >
        <button
            aria-label="Sections"
            title="Sections"
            aria-expanded={reading.drawer === 'Sections'}
            onclick={() => toggleDrawer('Sections')}
        >
            <span class="sections-icon" aria-hidden="true">{w.drawerOpen ? '▸' : '≡'}</span>
            <span class="optional">Sections</span>
        </button>
        <div class="control-group history">
            <button
                aria-label="Jump back"
                title="Jump back"
                disabled={!reading.back.length}
                onclick={() => w.traverse('back')}
            >
                <Undo2 size={15} />
            </button>
            <button
                aria-label="Jump forward"
                title="Jump forward"
                disabled={!reading.forward.length}
                onclick={() => w.traverse('forward')}
            >
                <Redo2 size={15} />
            </button>
        </div>
        <div class="control-group">
            <button
                title="Previous page"
                aria-label="Previous page"
                disabled={reading.page === 1}
                onclick={() => w.turnPage(reading.page - 1)}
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
                onclick={() => w.turnPage(reading.page + 1)}
            >
                <ArrowRight size={15} />
            </button>
        </div>
        <div class="control-group">
            <button
                title="Zoom out"
                aria-label="Zoom out"
                disabled={reading.zoom <= minZoom}
                onclick={() => zoom(-0.1)}
            >
                <Minus size={15} />
            </button>
            <button
                title="Fit width"
                aria-label={'Fit width — ' + Math.round(reading.zoom * 100) + '%'}
                onclick={() => key('w', false)}
            >
                {Math.round(reading.zoom * 100)}%
            </button>
            <button
                title="Zoom in"
                aria-label="Zoom in"
                disabled={reading.zoom >= maxZoom}
                onclick={() => zoom(0.1)}
            >
                <Plus size={15} />
            </button>
        </div>
        <button title="Find in PDF" aria-label="Find in PDF" aria-pressed={find} onclick={editSearch}>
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
                onfocus={() => (editingFind = true)}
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
                    {#if !pages.length}
                        Searching…
                    {:else if !editingFind && activeHit >= 0}
                        {activeHit + 1}/{matches.length}
                    {:else}
                        {matches.length} {matches.length === 1 ? 'match' : 'matches'}
                    {/if}
                </span>
            {/if}
            <button aria-label="Previous match" disabled={!matches.length} onclick={() => nextMatch(-1)}>
                <ChevronUp size={16} />
            </button>
            <button aria-label="Next match" disabled={!matches.length} onclick={() => nextMatch()}>
                <ChevronDown size={16} />
            </button>
            <button aria-label="Close find" onclick={closeSearch}><X size={16} /></button>
        </div>
    {/if}

    {#if loadFailed}
        <div class="failure">
            {#if failure === 'unavailable'}
                <p role="alert">PDF unavailable.</p>
                {#if paper.summary}
                    <button class="t-action" onclick={() => w.actionFor(paper.id, 'paper')}>Abstract</button>
                {/if}
                <button onclick={() => w.returnToCollection()}>Back</button>
            {:else}
                <p role="alert">Couldn’t display the PDF.</p>
                <button class="t-action" onclick={retry}>Retry</button>
                {#if !paper.sample}<a href={pdfUrl} target="_blank" rel="noreferrer">
                        Open original PDF
                    </a>{/if}
            {/if}
        </div>
    {:else}
        <div class={['viewport', { collapsed: !w.thumbnails }]}>
            {#if w.drawerOpen}
                <Drawer bind:this={drawer} {scroll} close={closeDrawer} />
            {/if}
            {#if w.thumbnails}
                <div class="rail" inert={w.drawerOpen}>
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
                    inert={w.drawerOpen}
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
                            matchIndex={!editingFind && matches[activeHit]?.page === n
                                ? matches[activeHit].index
                                : undefined}
                            onmatch={n === revealPage ? revealMatch : undefined}
                            annotations={reading.annotations}
                            onerror={fail}
                            preview={paper === openingPaper && n === 4}
                        />
                    {/each}
                </div>
            </div>
            {#if !sidebarShown}
                <button
                    class="open-sidebar"
                    aria-label="Open reader sidebar"
                    title="Show sidebar"
                    onclick={() => w.openSidebar()}
                >
                    <ChevronsLeft size={16} />
                </button>
            {/if}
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
        margin-left: var(--extension);
    }

    .paper-title {
        margin-left: calc(0px - var(--extension));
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

    .sections-icon {
        width: 15px;
        text-align: center;
        color: var(--cyan);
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

    .toolbar [aria-expanded='true'] {
        color: var(--cyan);
        background: #314252;
    }

    .viewport {
        --gap: min(2.5cqw, 16px);
        --rail: 22%;
        position: relative;
        display: flex;
        flex: 1;
        gap: 5px;
        min-height: 0;
        margin-top: var(--gap);
    }

    .viewport.collapsed {
        --rail: 24px;
    }

    .rail[inert],
    .open-thumbs[inert] {
        visibility: hidden;
    }

    .rail {
        display: flex;
        flex-direction: column;
        width: var(--rail);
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
        width: var(--rail);
        align-self: start;
        min-height: 32px;
    }

    .open-sidebar {
        align-self: center;
        flex: none;
        width: 24px;
        min-height: 32px;
        color: var(--cyan);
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

    @media (min-width: 1101px) {
        .paper-title {
            min-height: 5.18em;
            align-items: center;
        }
    }

    @container pdf (max-width: 475px) {
        .viewport,
        .viewport.collapsed {
            --rail: 0px;
        }

        .history:not(:has(button:enabled)),
        .history button:disabled,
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
