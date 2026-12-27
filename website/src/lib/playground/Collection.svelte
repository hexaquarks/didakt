<script lang="ts">
    import {
        ArrowDownAZ,
        Bookmark,
        Check,
        Download,
        Ellipsis,
        Folder,
        Mail,
        MailOpen,
        Plus,
        Search,
        Star,
        X
    } from '@lucide/svelte';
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
                return entries.toSorted((a, b) => b.year - a.year || b.id.localeCompare(a.id));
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
                return papers;
            default:
                return [];
        }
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

        if (browsing && key === 'g') {
            openSubjects();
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

        if (key === 's' && (project || browsing)) {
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
                    <label class="filter">
                        <Search size={15} />
                        <input
                            aria-label="Filter subjects"
                            placeholder="Filter subjects"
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
                {#if browsing && w.subject}
                    <button class="active-subject accent" onclick={() => chooseSubject()}>
                        {subjects[w.subject]}
                        <X size={15} />
                    </button>
                {/if}
                <div class="filter">
                    <Search size={15} />
                    <input
                        placeholder={notes ? 'Search notes' : 'Search papers'}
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
                    {#if project || browsing}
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
                            <button class="open-paper" onclick={() => open(paper.id)}>
                                <span class="sr-only">Open </span>
                                <img
                                    src={'/papers/covers/' + paper.id + '.webp'}
                                    alt=""
                                    width="200"
                                    height="258"
                                />
                                <span class="row-title">
                                    {paper.title}
                                    <small>{byline(paper)} <span class="muted">PLOS ONE</span></small>
                                    {#if notes}
                                        <span class="note">{w.readings[paper.id].note}</span>
                                    {:else}
                                        <small class="accent">{paper.subjects.join('  ')}</small>
                                    {/if}
                                </span>
                            </button>
                            <div class="row-tools">
                                {#if queue}
                                    <button
                                        title="Finish"
                                        aria-label={'Finish ' + paper.shortTitle}
                                        onclick={() => {
                                            w.toggleQueue(paper.id, true);
                                            w.focus('main');
                                        }}
                                    >
                                        <Check size={16} />
                                    </button>
                                {:else if inbox}
                                    <button
                                        aria-label={(w.readIds.includes(paper.id)
                                            ? 'Mark unread — '
                                            : 'Mark read — ') + paper.shortTitle}
                                        title={w.readIds.includes(paper.id) ? 'Mark unread' : 'Mark read'}
                                        onclick={() => {
                                            w.toggleRead(paper.id);
                                            w.focus('main');
                                        }}
                                    >
                                        {#if w.readIds.includes(paper.id)}<MailOpen size={16} />{:else}<Mail
                                                size={16}
                                            />{/if}
                                    </button>
                                {:else}
                                    <button
                                        class="bookmark"
                                        aria-pressed={w.saved.includes(paper.id)}
                                        aria-label={(w.saved.includes(paper.id)
                                            ? 'Remove from saved papers — '
                                            : 'Save ') + paper.shortTitle}
                                        title={w.saved.includes(paper.id)
                                            ? 'Remove from saved papers'
                                            : 'Save paper'}
                                        onclick={() => w.toggleSaved(paper.id)}
                                    >
                                        <Bookmark
                                            size={15}
                                            fill={w.saved.includes(paper.id) ? 'currentColor' : 'none'}
                                        />
                                    </button>
                                {/if}
                                <button
                                    title="Actions"
                                    aria-label={'Actions for ' + paper.shortTitle}
                                    onclick={() => w.actionFor(paper.id)}
                                >
                                    <Ellipsis size={16} />
                                </button>
                            </div>
                        </div>
                    {:else}
                        <div class="empty">
                            {#if w.search}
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
            <button onclick={() => w.actionFor(current.id)}><kbd>a</kbd> Actions</button>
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
    .star,
    .row-tools button {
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
        text-align: left;
        padding: 1.1em;
        gap: 1.4em;
    }

    .result {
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

    .row-title small:not(.accent) {
        color: var(--lavender);
    }

    .note {
        color: var(--meta);
        white-space: pre-wrap;
    }

    .row-tools {
        display: grid;
        margin: 7px 5px 0 0;
    }

    .bookmark[aria-pressed='true'] {
        color: var(--lime);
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

        .row-tools {
            margin-right: 0;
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
