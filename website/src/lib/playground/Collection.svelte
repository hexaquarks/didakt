<script lang="ts">
    import { ArrowDownAZ, Bookmark, Download, Folder, Plus, Search, Star, X } from '@lucide/svelte';
    import { onMount, tick } from 'svelte';
    import { citations } from './citations';
    import { byline, matchesPaper, paperById, papers, subjects, type Paper, type Subject } from './papers';
    import { useWorkspace } from './workspace.svelte';

    const w = useWorkspace();
    const codes = Object.keys(subjects) as Subject[];
    let list = $state<HTMLDivElement>()!;
    let search = $state<HTMLInputElement>()!;
    let subjectSearch = $state<HTMLInputElement>()!;
    let subjectToggle = $state<HTMLButtonElement>()!;
    let favorites = $state(false);
    let compactSubjects = $state(false);
    let subjectFilter = $state('');
    const windows = [0, 7, 30];
    let windowIndex = $state(0);
    let days = $derived(windows[windowIndex]);
    let cutoff = $derived(Date.now() - days * 86_400_000);

    let browsing = $derived(w.collection === 'Browse');
    let inbox = $derived(w.collection === 'What’s new');
    let queue = $derived(w.collection === 'Reading queue');
    let project = $derived(w.collection === 'Project');
    let notes = $derived(w.collection === 'All notes');
    let choosing = $derived(w.collection === 'Manage projects');
    let activity = $derived(w.collection === 'Activity');
    let subjectList = $derived(
        codes.filter((code) => {
            const name = subjects[code] + ' ' + code;
            return (
                (!favorites || w.following.includes(code)) &&
                name.toLowerCase().includes(subjectFilter.trim().toLowerCase())
            );
        })
    );

    let results = $derived(
        ordered(source()).filter((paper) => {
            if (browsing && w.subject && !paper.subjects.includes(w.subject)) {
                return false;
            }

            if (browsing && days && Date.parse(paper.published) < cutoff) {
                return false;
            }

            const text = w.readings[paper.id].note.toLowerCase();
            return matchesPaper(paper, w.search) || (notes && text.includes(w.search.trim().toLowerCase()));
        })
    );
    let current = $derived(results.find((paper) => paper.id === w.selectedId) ?? results[0]);

    const sorts = ['Original', 'Title', 'Author', 'Newest'] as const;
    let bibliography = $derived(w.project.ids.map((id) => citations[id].BibTeX).join('\n\n'));
    let exportLink = $state<HTMLAnchorElement>()!;

    onMount(revealSelection);

    function revealSelection() {
        const row = list?.querySelector<HTMLElement>('[aria-current]');
        if (!row) {
            return;
        }

        const bounds = list.getBoundingClientRect();
        const { top, bottom } = row.getBoundingClientRect();
        if (top < bounds.top) {
            list.scrollTop += top - bounds.top;
        } else if (bottom > bounds.bottom) {
            list.scrollTop += bottom - bounds.bottom;
        }
    }

    function ordered(entries: Paper[]) {
        switch (w.sort) {
            case 'Title':
                return entries.toSorted((a, b) => a.title.localeCompare(b.title));
            case 'Author':
                return entries.toSorted((a, b) => byline(a).localeCompare(byline(b)));
            case 'Newest':
                return entries.toSorted((a, b) => b.published.localeCompare(a.published));
            default:
                return entries;
        }
    }

    async function cycleOrder() {
        const focused = document.activeElement;
        w.selectedId = current?.id ?? w.activeId;
        w.sort = sorts[(sorts.indexOf(w.sort) + 1) % sorts.length];

        // Moving a keyed row can blur its button even when the paper stays selected.
        await tick();
        if (
            focused instanceof HTMLElement &&
            list?.contains(focused) &&
            document.activeElement === document.body
        ) {
            focused.focus({ preventScroll: true });
        }
        revealSelection();
    }

    function selectAfterFilter() {
        if (list.contains(document.activeElement)) {
            if (current?.id === w.selectedId) {
                tick().then(revealSelection);
                return;
            }
            w.focus('main');
        }

        w.selectedId = results[0]?.id ?? w.activeId;
        list.scrollTop = 0;
    }

    function filterPapers(query: string) {
        w.search = query;
        selectAfterFilter();
    }

    function source(): Paper[] {
        switch (w.collection) {
            case 'Saved papers':
                return w.saved.map(paperById);
            case 'Reading queue':
                return w.queue.map(paperById);
            case 'Project':
                return w.project.ids.map(paperById);
            case 'All notes':
                return w.noted;
            case 'What’s new':
                return w.unreadOnly ? w.unread : w.feed;
            case 'Browse':
                return papers.toSorted((a, b) => b.published.localeCompare(a.published));
            default:
                return [];
        }
    }

    function progress(paper: Paper) {
        const count = w.readings[paper.id].viewed.length;
        return Math.round((100 * count) / paper.pages);
    }

    function open(id: string) {
        w.openPaper(id);
        if (notes) {
            w.showSide('Notes');
        }
    }

    function chooseSubject(code?: Subject) {
        w.subject = code;
        compactSubjects = false;
        w.status = '';
        filterPapers('');
        w.focus('main');
    }

    export function subjectsOpen() {
        return Boolean(compactSubjects && subjectToggle?.offsetWidth);
    }

    async function openSubjects() {
        compactSubjects = true;
        await tick();
        subjectSearch.focus();
    }

    function subjectSearchKey(event: KeyboardEvent) {
        if (event.key === 'Escape') {
            event.preventDefault();
            subjectFilter = '';
            compactSubjects = false;
            w.focus('main');
        } else if (event.key === 'Enter' && subjectList.length) {
            event.preventDefault();
            chooseSubject(subjectList[0]);
        } else if (event.key === 'ArrowDown') {
            event.preventDefault();
            subjectSearch
                .closest('.subject-list')
                ?.querySelector<HTMLButtonElement>('.subject-name')
                ?.focus();
        }
    }

    function subjectKey(key: string) {
        const focused = document.activeElement;
        const panel = focused?.closest('.subject-list');
        if (!panel) {
            return false;
        }

        const choices = Array.from(panel.querySelectorAll<HTMLButtonElement>('.subject-name'));
        const index = choices.findIndex((button) => button.parentElement?.contains(focused));
        if (key === 's' && index >= 0) {
            w.toggleSubject(subjectList[index]);
            if (favorites) {
                subjectSearch.focus();
            }
            return true;
        }

        if (key === 'ArrowDown' || key === 'j') {
            choices[Math.min(index + 1, choices.length - 1)]?.focus();
            return true;
        }

        if (key === 'ArrowUp' || key === 'k') {
            choices[Math.max(index - 1, 0)]?.focus();
            return true;
        }

        return false;
    }

    async function move(direction: number) {
        const position = results.indexOf(current);
        const target = results[position + direction];
        if (target) {
            w.selectedId = target.id;
            await tick();
            list.querySelector<HTMLButtonElement>('[aria-current] .open-paper')?.focus();
        }
    }

    function searchKey(event: KeyboardEvent) {
        if (event.key === 'Escape') {
            event.preventDefault();
            filterPapers('');
            w.focus('main');
        } else if (event.key === 'Enter' && current) {
            event.preventDefault();
            open(current.id);
        } else if (event.key === 'ArrowDown') {
            event.preventDefault();
            list.querySelector<HTMLButtonElement>('.open-paper')?.focus();
        }
    }

    export function key(key: string) {
        if (key === 'Escape') {
            if (subjectsOpen()) {
                compactSubjects = false;
                w.focus('main');
            } else if (w.search) {
                filterPapers('');
            } else if (w.tabIds.length) {
                w.openPaper(w.activeId);
            } else {
                w.focus('tree');
            }
            return true;
        }

        if (choosing && key === 'n') {
            w.dialog = 'project-name';
            return true;
        }

        if (activity || choosing) {
            return false;
        }

        if (browsing && subjectKey(key)) {
            return true;
        }

        if (browsing && key === 'f') {
            openSubjects();
            return true;
        }

        if (browsing && key === 'g') {
            w.subject = undefined;
            selectAfterFilter();
            w.focus('main');
            return true;
        }

        if (browsing && key === 'v') {
            favorites = !favorites;
            return true;
        }

        if (browsing && key === 'x') {
            filterPapers('');
            return true;
        }

        if (browsing && key === 'd') {
            windowIndex = (windowIndex + 1) % windows.length;
            selectAfterFilter();
            w.focus('main');
            return true;
        }

        if (key === '/') {
            compactSubjects = false;
            tick().then(() => search.focus());
            return true;
        }

        if (subjectsOpen()) {
            return false;
        }

        if (key === 's' && project) {
            cycleOrder();
            return true;
        }

        if (inbox && key === 'f') {
            w.unreadOnly = !w.unreadOnly;
            selectAfterFilter();
            return true;
        }

        if (inbox && key === 'b') {
            w.showCollection('Browse');
            return true;
        }

        if (project && key === '+') {
            w.dialog = 'add-papers';
            return true;
        }

        if (project && key === 'e' && exportLink) {
            exportLink.click();
            return true;
        }

        if (key === 'u' && queue) {
            w.restoreQueue();
            return true;
        }

        if (!current) {
            return false;
        }

        switch (key) {
            case 'ArrowUp':
            case 'k':
                move(-1);
                break;
            case 'ArrowDown':
            case 'j':
                move(1);
                break;
            case 'Home':
                move(-results.indexOf(current));
                break;
            case 'End':
                move(results.length - 1 - results.indexOf(current));
                break;
            case 'Enter':
                open(current.id);
                break;
            case 'm':
                if (!inbox) {
                    return false;
                }
                w.toggleRead(current.id);
                w.focus('main');
                break;
            case 'a':
                w.actionFor(current.id);
                break;
            case 'b':
                w.actionFor(current.id, 'paper');
                break;
            case 'x':
                if (queue) {
                    w.toggleQueue(current.id);
                    w.focus('main');
                } else if (project) {
                    w.toggleProject(w.projectIndex, current.id);
                    w.focus('main');
                } else if (w.collection === 'Saved papers') {
                    w.toggleSaved(current.id);
                } else {
                    return false;
                }
                break;
            case 'f':
                if (!queue) {
                    return false;
                }
                w.toggleQueue(current.id, true);
                w.focus('main');
                break;
            default:
                return false;
        }

        return true;
    }
</script>

<div class="collection">
    <div class="collection-title">
        {#if browsing}
            <Search size={16} />
        {:else if w.collection === 'Saved papers'}
            <Bookmark size={16} fill="currentColor" />
        {/if}
        <span>{project ? w.project.name : w.collection}</span>
        {#if choosing}
            <button class="t-action" onclick={() => (w.dialog = 'project-name')}>
                <Plus size={15} /> New project
            </button>
        {:else if !activity}
            <span class="muted">{results.length} {results.length === 1 ? 'paper' : 'papers'}</span>
            {#if browsing}
                <button
                    class="small-subjects"
                    aria-expanded={compactSubjects}
                    bind:this={subjectToggle}
                    onclick={() => (compactSubjects = !compactSubjects)}
                >
                    {compactSubjects ? 'Papers' : 'Subjects'}
                </button>
            {:else if project}
                <button class="accent" onclick={() => (w.dialog = 'add-papers')}>
                    <Plus size={15} /> Add papers
                </button>
                {#if bibliography}
                    <a
                        class="accent"
                        bind:this={exportLink}
                        download={w.project.name + '.bib'}
                        href={'data:application/x-bibtex;charset=utf-8,' + encodeURIComponent(bibliography)}
                        aria-label="Export bibliography as BibTeX"
                        title="Export bibliography as BibTeX"
                    >
                        <Download size={15} /> <span class="export-label">BibTeX</span>
                    </a>
                {/if}
            {:else if inbox}
                <button
                    class="accent"
                    aria-pressed={w.unreadOnly}
                    onclick={() => {
                        w.unreadOnly = !w.unreadOnly;
                        selectAfterFilter();
                    }}
                >
                    {w.unreadOnly ? 'Unread only' : 'All papers'}
                </button>
            {/if}
        {/if}
    </div>

    {#if choosing}
        <div class="simple-list">
            {#each w.projects as entry, index}
                <button
                    onclick={() => {
                        w.projectIndex = index;
                        w.showCollection('Project');
                    }}
                >
                    <Folder size={16} /> <span>{entry.name}</span>
                    <span class="muted">
                        {entry.ids.length}
                        {entry.ids.length === 1 ? 'paper' : 'papers'}
                    </span>
                </button>
            {/each}
        </div>
    {:else if activity}
        <div class="simple-list">
            {#each w.history as action}
                <p>{action}</p>
            {:else}
                <p class="muted">No library changes this session.</p>
            {/each}
        </div>
    {:else}
        <div class="results">
            {#if browsing}
                <div class={['subject-list', { visible: compactSubjects }]}>
                    <div class="filter-mode">
                        <button aria-pressed={!favorites} onclick={() => (favorites = false)}>All</button>
                        <button aria-pressed={favorites} onclick={() => (favorites = true)}>
                            <Star size={14} /> Favorites
                        </button>
                    </div>
                    <div class="column-title">Subjects</div>
                    <label class="filter">
                        <Search size={15} />
                        <input
                            aria-label="Filter subjects"
                            placeholder="Filter"
                            bind:value={subjectFilter}
                            bind:this={subjectSearch}
                            onkeydown={subjectSearchKey}
                        />
                    </label>
                    <button class="all" aria-pressed={!w.subject} onclick={() => chooseSubject()}>
                        All subjects
                    </button>
                    {#each subjectList as code}
                        <div class="subject">
                            <button
                                class="star"
                                aria-label={w.following.includes(code)
                                    ? 'Unfollow ' + subjects[code]
                                    : 'Follow ' + subjects[code]}
                                aria-pressed={w.following.includes(code)}
                                onclick={() => w.toggleSubject(code)}
                            >
                                <Star size={15} fill={w.following.includes(code) ? 'currentColor' : 'none'} />
                            </button>
                            <button
                                class="subject-name"
                                aria-pressed={w.subject === code}
                                onclick={() => chooseSubject(code)}
                            >
                                {subjects[code]} <small class="accent">{code}</small>
                            </button>
                        </div>
                    {:else}
                        <p class="muted">
                            {favorites && !w.following.length
                                ? 'No starred subjects.'
                                : 'No matching subjects.'}
                        </p>
                    {/each}
                </div>
            {/if}
            <div class="papers">
                {#if browsing}
                    <div class="feed-order muted">
                        Newest
                        <button onclick={() => key('d')}>
                            <kbd>d</kbd>
                            {days ? 'Last ' + days + ' days' : 'Any date'}
                        </button>
                    </div>
                {/if}
                {#if browsing && w.subject}
                    <button class="active-subject accent" onclick={() => chooseSubject()}>
                        {subjects[w.subject]}
                        <X size={15} />
                    </button>
                {:else if browsing}
                    <div class="column-title">All subjects</div>
                {/if}
                <div class="filter">
                    <Search size={15} />
                    <input
                        placeholder={notes ? 'Search notes' : 'Search'}
                        aria-label={notes ? 'Search notes' : 'Search papers'}
                        type="text"
                        value={w.search}
                        bind:this={search}
                        onkeydown={searchKey}
                        oninput={(event) => filterPapers(event.currentTarget.value)}
                    />
                    {#if w.search}
                        <button
                            aria-label="Clear search"
                            onclick={() => {
                                filterPapers('');
                                search.focus();
                            }}
                        >
                            <X size={15} />
                        </button>
                    {/if}
                    {#if project}
                        <button
                            class="sort"
                            aria-label={'Sort papers — ' + w.sort}
                            title="Sort papers"
                            onclick={cycleOrder}
                        >
                            <ArrowDownAZ size={15} />
                            {w.sort === 'Original' ? 'Sort' : w.sort}
                        </button>
                    {/if}
                </div>
                <div class="paper-list" bind:this={list}>
                    {#each results as paper (paper.id)}
                        <div
                            class="result"
                            aria-current={paper === current ? 'true' : undefined}
                            onfocusin={() => (w.selectedId = paper.id)}
                        >
                            <button
                                class="open-paper"
                                aria-pressed={paper === current}
                                onclick={() => (w.selectedId = paper.id)}
                                onkeydown={(event) => {
                                    if (event.key === 'Enter') {
                                        event.preventDefault();
                                        open(paper.id);
                                    }
                                }}
                            >
                                <img
                                    src={'/papers/covers/' + paper.id + '.webp'}
                                    alt=""
                                    width="200"
                                    height="258"
                                />
                                <span class="row-title">
                                    {paper.title}
                                    <span class="metadata">
                                        <span class="authors">{paper.authors.join(', ')}</span>
                                        <span class="muted">{paper.pmcid}</span>
                                        <time class="muted" datetime={paper.published}>
                                            {paper.published}
                                        </time>
                                    </span>
                                    {#if notes}
                                        <span class="note">{w.readings[paper.id].note}</span>
                                    {:else}
                                        <small class="accent">{paper.subjects.join('  ')}</small>
                                        {#if !browsing && !inbox}
                                            <span class="progress muted">
                                                <span class="track">
                                                    <span style:width={progress(paper) + '%'}></span>
                                                </span>
                                                {progress(paper)}%
                                            </span>
                                        {/if}
                                    {/if}
                                </span>
                            </button>
                            {#if (queue || w.collection === 'Saved papers') && w.readings[paper.id].note.trim()}
                                <button
                                    class="note-link accent"
                                    onclick={() => {
                                        w.openPaper(paper.id);
                                        w.showSide('Notes');
                                    }}
                                >
                                    Notes
                                </button>
                            {/if}
                        </div>
                    {:else}
                        <div class="empty">
                            {#if browsing && days}
                                <p>No sample papers in the last {days} days.</p>
                            {:else if w.search}
                                <p>No matches for “{w.search}”.</p>
                            {:else if inbox && w.unreadOnly}
                                <p>No unread papers.</p>
                                <button class="accent" onclick={() => (w.unreadOnly = false)}>
                                    Show all papers
                                </button>
                            {:else}
                                <p>{notes ? 'No notes yet.' : 'No papers here yet.'}</p>
                                <button class="accent" onclick={() => w.showCollection('Browse')}>
                                    Browse papers
                                </button>
                            {/if}
                        </div>
                    {/each}
                </div>
            </div>
        </div>
    {/if}

    <div class="pane-footer">
        {#if queue && w.undoQueue}
            <button
                onclick={() => {
                    w.restoreQueue();
                    w.focus('main');
                }}
            >
                <kbd>u</kbd> Undo
            </button>
        {/if}
        {#if current}
            <button onclick={() => open(current.id)}><kbd>Enter</kbd> Open</button>
            {#if queue}
                <button onclick={() => key('f')}><kbd>f</kbd> Finish</button>
            {/if}
            {#if queue || project || w.collection === 'Saved papers'}
                <button onclick={() => key('x')}><kbd>x</kbd> Remove</button>
            {:else if inbox}
                <button onclick={() => key('m')}>
                    <kbd>m</kbd>
                    {w.readIds.includes(current.id) ? 'Mark unread' : 'Mark read'}
                </button>
            {/if}
            {#if !notes}
                <button onclick={() => w.actionFor(current.id)}><kbd>a</kbd> Actions</button>
            {/if}
        {/if}
        {#if w.tabIds.length}
            <button onclick={() => w.openPaper(w.activeId)}><kbd>Esc</kbd> Back</button>
        {/if}
    </div>
</div>

<style>
    .collection {
        height: 100%;
        display: flex;
        flex-direction: column;
        container-type: inline-size;
        padding: 1.3em 1.5em 0;
    }

    .collection-title,
    .simple-list button,
    .filter-mode,
    .filter,
    .subject,
    .result,
    .open-paper,
    .active-subject {
        display: flex;
        align-items: center;
        gap: 0.65em;
    }

    .collection-title {
        flex: none;
        margin-bottom: 1em;
        color: var(--cyan);
        min-height: 32px;
    }

    .collection-title span:first-child {
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }

    .collection-title button {
        margin-left: auto;
    }

    .collection-title a,
    .collection-title button.accent,
    .filter .sort {
        display: inline-flex;
        width: auto;
        min-height: 32px;
        white-space: nowrap;
        align-items: center;
        gap: 0.4em;
        text-decoration: none;
    }

    .small-subjects {
        display: none;
    }

    .results,
    .papers,
    .simple-list {
        position: relative;
        flex: 1;
        display: flex;
        gap: 14px;
        min-height: 0;
        min-width: 0;
    }

    .papers,
    .simple-list {
        flex-direction: column;
    }

    .subject-list {
        flex: none;
        width: 28%;
        overflow-y: auto;
        padding-right: 14px;
        border-right: 1px solid var(--line);
    }

    .filter-mode {
        gap: 10px;
        margin-bottom: 14px;
    }

    .filter-mode button,
    .small-subjects,
    .all,
    .subject-name {
        text-align: left;
        padding: 5px 8px;
    }

    .filter-mode button {
        display: flex;
        gap: 5px;
        align-items: center;
    }

    .filter-mode [aria-pressed='true'],
    .small-subjects,
    .all[aria-pressed='true'],
    .subject-name[aria-pressed='true'] {
        color: var(--text);
        background: #354c66;
    }

    .filter {
        color: var(--meta);
        padding: 2px 10px;
        min-height: 40px;
        border: 1px solid var(--muted-terminal);
        flex: none;
    }

    .filter:focus-within {
        border-color: var(--cyan);
    }

    .filter input {
        color: var(--text);
        width: 100%;
        min-height: 30px;
    }

    .filter button,
    .star {
        display: grid;
        place-items: center;
        width: 34px;
        height: 36px;
        flex: none;
    }

    .all {
        width: 100%;
        margin-block: 1em 0.6em;
    }

    .subject {
        gap: 0;
        align-items: flex-start;
        margin-bottom: 4px;
    }

    .subject-name {
        flex: 1;
        overflow-wrap: anywhere;
    }

    .star[aria-pressed='true'] {
        color: #f9bc60;
    }

    .paper-list,
    .simple-list {
        overflow-y: auto;
        min-height: 0;
    }

    .result,
    .open-paper {
        align-items: flex-start;
        gap: 8px;
    }

    .open-paper {
        flex: 1;
        min-width: 0;
        text-align: left;
        padding: 1.25em 0.75em 1.25em 2em;
        gap: 1.4em;
    }

    .result {
        position: relative;
        border-left: 4px solid transparent;
    }

    .result[aria-current] {
        border-color: var(--cyan);
        background: var(--select);
    }

    .open-paper img {
        width: clamp(48px, 10%, 75px);
        height: auto;
    }

    .row-title,
    .simple-list span {
        overflow-wrap: anywhere;
    }

    .collection small,
    .note {
        display: block;
        margin-top: 4px;
        font-size: inherit;
    }

    .row-title {
        min-width: 0;
        flex: 1;
    }

    .metadata,
    .progress {
        display: flex;
        align-items: baseline;
        gap: 1.2ch;
        margin-top: 0.15em;
    }

    .authors {
        color: var(--lavender);
        white-space: nowrap;
        text-overflow: ellipsis;
        overflow: hidden;
        max-width: 50ch;
    }

    .metadata .muted {
        flex-shrink: 0;
    }

    time {
        margin-left: auto;
        white-space: nowrap;
    }

    .progress {
        margin-top: 0.35em;
        align-items: center;
        gap: 2ch;
    }

    .track {
        width: min(45%, 40ch);
        height: 2px;
        background: #575967;
    }

    .track span {
        display: block;
        height: 100%;
        background: var(--cyan);
    }

    .note-link {
        position: absolute;
        right: 1em;
        bottom: 1em;
        text-decoration: underline;
        min-height: 26px;
    }

    .feed-order,
    .column-title {
        display: flex;
        align-items: center;
        min-height: 32px;
        margin-bottom: 0.5em;
    }

    .feed-order {
        gap: 2ch;
    }

    .feed-order button {
        min-height: 30px;
    }

    .column-title {
        font-weight: 600;
    }

    .note {
        color: var(--meta);
        white-space: pre-wrap;
    }

    .simple-list {
        gap: 0;
    }

    .simple-list button,
    .simple-list p {
        padding: 1.1em;
        border-bottom: 1px solid var(--line);
        text-align: left;
        overflow-wrap: anywhere;
    }

    .simple-list .muted {
        margin-left: auto;
        white-space: nowrap;
    }

    .empty {
        margin: 1em 0;
        overflow-wrap: anywhere;
    }

    .empty button {
        margin-top: 14px;
        min-height: 36px;
    }

    @container (max-width: 720px) {
        .small-subjects {
            display: block;
        }

        .subject-list {
            display: none;
        }

        .subject-list.visible + .papers {
            display: none;
        }

        .subject-list.visible {
            display: block;
            position: absolute;
            inset: 0;
            width: 100%;
            background: black;
            z-index: 2;
            padding-inline: 6px;
            border: 0;
        }
    }

    @container (max-width: 460px) {
        .export-label,
        .collection-title:has(a) .muted {
            display: none;
        }

        .open-paper {
            gap: 0.65em;
            padding: 0.9em 0.5em;
        }

        .open-paper img {
            display: none;
        }

        .metadata {
            display: grid;
            grid-template-columns: minmax(0, 1fr) auto;
            gap: 0 1ch;
        }

        .authors {
            grid-column: 1 / -1;
            max-width: 100%;
        }

        .note-link {
            right: 0.5em;
            bottom: 0.55em;
        }

        .feed-order,
        .column-title {
            min-height: 24px;
            margin: 0;
        }
    }

    @media (max-width: 800px) {
        .collection {
            padding: 0.75em 0.7em 0;
        }
    }

    @media (pointer: coarse) {
        .filter input {
            font-size: 16px;
        }
    }
</style>
