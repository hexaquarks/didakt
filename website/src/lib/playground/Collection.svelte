<script lang="ts">
    import { ArrowDownAZ, Bookmark, Download, Folder, Plus, Search, FileText, X } from '@lucide/svelte';
    import { onMount, tick, untrack } from 'svelte';
    import PaperPreview from './PaperPreview.svelte';
    import SubjectTree from './SubjectTree.svelte';
    import { subjects, includesSubject } from './catalog';
    import { citationFor } from './citations';
    import {
        citing,
        fromProvider,
        byline,
        matchesPaper,
        paperById,
        papers,
        type Paper,
        type Subject
    } from './papers';
    import { useWorkspace } from './workspace.svelte';

    import browseArt from '../../../../app/assets/empty/browse.png';
    import savedArt from '../../../../app/assets/empty/saved.png';
    import notesArt from '../../../../app/assets/empty/notes.png';
    import queueArt from '../../../../app/assets/empty/queue.png';
    import projectsArt from '../../../../app/assets/empty/projects.png';

    const w = useWorkspace();
    let tree = $state<SubjectTree>()!;
    let subjectPane = $state(
        untrack(() => w.collection === 'Browse' && !w.subject && !w.search && !w.titleDraft)
    );
    let editingFilter = $state(false);
    let searchDraft = $state<string>();
    let provider = $state(w.provider);
    let list = $state<HTMLDivElement>()!;
    let search = $state<HTMLInputElement>()!;
    const examples = [
        { label: 'Crows and tool use', query: 'crows tool use' },
        { label: 'Spatial memory', query: 'spatial memory' },
        { label: 'Star clusters', query: 'star clusters' }
    ];
    const suggestions = $derived.by(() => {
        const recent = w.recentSearches.map((query) => ({ label: query, query }));
        const other = examples.filter(
            (item) => !recent.some(({ query }) => query.toLowerCase() === item.query)
        );
        return [...recent, ...other].slice(0, examples.length);
    });
    let suggestion = $state(-1);
    const windows = [0, 7, 30];
    let days = $derived(windows[w.publicationWindow]);
    let cutoff = $derived(Date.now() - days * 86_400_000);

    const supportsMostCited = $derived(
        w.provider === 'All providers' || w.provider === 'OpenAlex' || w.provider === 'Europe PMC'
    );
    const supportsBestMatch = $derived(w.provider !== 'USGS');
    const canSortFeed = $derived(supportsMostCited || (supportsBestMatch && !!w.search.trim()));

    let browsing = $derived(w.collection === 'Browse');
    let idle = $derived(browsing && !w.subject && !w.search);
    let inbox = $derived(w.collection === 'What’s new');
    let queue = $derived(w.collection === 'Reading queue');
    let project = $derived(w.collection === 'Project');
    let notes = $derived(w.collection === 'All notes');
    let placeholder = $derived.by(() => {
        if (idle) {
            return 'Search papers by topic or title';
        }
        return notes ? 'Search notes' : 'Search';
    });
    let notebook = $derived(w.collection === 'Notebook');
    let editor = $state<HTMLTextAreaElement>()!;
    let showNotes = $state(false);
    let manager = $state<HTMLDivElement>();
    let choosing = $derived(w.collection === 'Manage projects');
    let abstract = $state(false);
    let saved = $derived(w.collection === 'Saved papers');
    let results = $derived(
        ordered(source()).filter((paper) => {
            if (browsing && w.subject && !includesSubject(w.subject, paper.subjects)) {
                return false;
            }

            if (browsing && days && Date.parse(paper.published) < cutoff) {
                return false;
            }

            const text = notes ? w.readings[paper.id].note.toLowerCase() : '';
            return matchesPaper(paper, w.search) || (notes && text.includes(w.search.trim().toLowerCase()));
        })
    );
    let startedCount = $derived(results.filter((paper) => w.continuing.includes(paper.id)).length);
    let current = $derived(results.find((paper) => paper.id === w.selectedId) ?? results[0]);

    const emptyCollection = $derived(
        (saved || queue || notes) && !current && !w.search && !(queue && w.undoQueue)
    );
    const multipleTabs = $derived(w.tabIds.length > 1);
    const openPaper = $derived.by(() => {
        const id = multipleTabs ? w.chosenTab : w.tabIds[0];
        if (id && w.tabIds.includes(id)) {
            return paperById(id);
        }
    });
    const canFindRecent = $derived(
        w.recentPapers.length > 0 && (idle || (emptyCollection && !notes && !w.tabIds.length))
    );
    const firstProject = $derived(!w.projects.length && !w.showArchived);
    const invitation = $derived.by(() => {
        if (queue) {
            return { art: queueArt, title: 'No papers in the queue' };
        }
        if (notes) {
            return { art: notesArt, title: 'No notes yet' };
        }
        return { art: savedArt, title: 'No saved papers' };
    });
    const paperAction = $derived.by(() => {
        if (notes) {
            return 'Write a note';
        }
        if (queue && openPaper) {
            return w.saved.includes(openPaper.id) ? 'Add to queue' : 'Bookmark & queue';
        }
        return 'Bookmark paper';
    });

    const sorts = ['Original', 'Title', 'Author', 'Newest'] as const;
    let bibliography = $derived(w.project.ids.map((id) => citationFor(id, 'BibTeX')).join('\n\n'));
    let exportLink = $state<HTMLAnchorElement>()!;

    onMount(revealSelection);

    $effect(() => {
        if (browsing && provider !== w.provider) {
            provider = w.provider;
            const unsupportedSort =
                (w.feedSort === 'Most cited' && !supportsMostCited) ||
                (w.feedSort === 'Best match' && !supportsBestMatch);
            if (unsupportedSort) {
                w.feedSort = 'Newest';
            }

            selectAfterFilter();
        }
    });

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

    function sortFeed() {
        if (!canSortFeed) {
            return;
        }

        if (w.feedSort === 'Newest' && w.search.trim()) {
            w.feedSort = 'Best match';
        } else if (w.feedSort !== 'Most cited' && supportsMostCited) {
            w.feedSort = 'Most cited';
        } else {
            w.feedSort = 'Newest';
        }
        subjectPane = false;
        selectAfterFilter();
        w.focus('main');
    }

    function browseResults() {
        if (!w.subject && !w.search.trim()) return [];
        const newest = papers
            .filter(
                (paper) =>
                    fromProvider(paper, w.provider) &&
                    (!w.subject || includesSubject(w.subject, paper.subjects))
            )
            .toSorted((a, b) => b.published.localeCompare(a.published));
        if (w.feedSort === 'Newest') return newest;

        // Rank only the bundled papers and citations. No provider runs in this demo.
        const words = w.search.toLowerCase().split(/\s+/);
        function score(paper: Paper) {
            if (w.feedSort === 'Most cited') {
                return citing(paper.id).length;
            }
            return words.filter((term) => paper.title.toLowerCase().includes(term)).length;
        }
        return newest.sort((a, b) => score(b) - score(a));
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

    function runSuggestion(query: string) {
        subjectPane = false;
        filterPapers(query);
        w.focus('main');
    }

    function filterPapers(query: string) {
        suggestion = -1;
        w.search = query;
        if (browsing) {
            if (query.trim()) {
                const previous = w.recentSearches.filter(
                    (item) => item.toLowerCase() !== query.toLowerCase()
                );
                w.recentSearches = [query, ...previous].slice(0, examples.length);
            }
            w.feedSort = query.trim() && supportsBestMatch ? 'Best match' : 'Newest';
        }

        searchDraft = undefined;
        selectAfterFilter();
    }

    function source(): Paper[] {
        switch (w.collection) {
            case 'Saved papers':
                return w.saved.map(paperById);
            case 'Reading queue':
                return [...w.continuing, ...w.upNext].map(paperById);
            case 'Project':
                return w.project.ids.map(paperById);
            case 'All notes':
                return w.noted;
            case 'What’s new':
                return w.unreadOnly ? w.unread : w.feed;
            case 'Browse':
                return browseResults();
            default:
                return [];
        }
    }

    function progress(paper: Paper) {
        if (w.finished.includes(paper.id)) return 100;
        const count = w.readings[paper.id].viewed.length;
        return Math.round((100 * count) / paper.pages);
    }

    function open(id: string) {
        w.openPaper(id);
        if (notes) {
            w.showSide('Notes');
        }
    }

    function chooseSubject(code?: Subject, keyboard = true) {
        suggestion = -1;
        w.subject = code;
        subjectPane = !keyboard;
        w.status = '';
        selectAfterFilter();
        w.focus('main');
    }

    export function hasActiveFilter() {
        return (
            browsing &&
            Boolean(
                abstract || (subjectPane && w.subjectFilter) || editingFilter || searchDraft !== undefined
            )
        );
    }

    async function searchPapers() {
        subjectPane = false;
        await tick();
        search.focus();
    }

    function switchPane() {
        subjectPane = !subjectPane;
        if (subjectPane) tick().then(() => tree.reveal());
        w.focus('main');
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
        if (event.isComposing) return;
        if (event.key === 'Escape') {
            event.preventDefault();
            if (!browsing) filterPapers('');
            searchDraft = undefined;
            w.focus('main');
        } else if (browsing && event.key === 'Tab') {
            event.preventDefault();
            tree.focusFilter();
        } else if (browsing && event.ctrlKey && event.key === 'u') {
            event.preventDefault();
            searchDraft = '';
        } else if (browsing && event.key === 'Enter') {
            event.preventDefault();
            filterPapers((searchDraft ?? w.search).trim());
            w.focus('main');
        } else if (browsing) {
            return;
        } else if (event.key === 'Enter' && current) {
            event.preventDefault();
            open(current.id);
        } else if (event.key === 'ArrowDown') {
            event.preventDefault();
            list.querySelector<HTMLButtonElement>('.open-paper')?.focus();
        }
    }

    function manageProject(key: string) {
        const visible = w.managerProjects;
        const index = visible.indexOf(w.project);
        if (key === 'n') {
            w.dialog = 'project-name';
        } else if (key === 'f' && !firstProject) {
            w.showArchived = !w.showArchived;
            w.selectVisibleProject();
        } else if (index === -1) {
            return false;
        } else if (key === 'a') {
            w.dialog = 'project-actions';
        } else if (key === 'Enter' && !w.showArchived) {
            w.showCollection('Project');
        } else if (['j', 'k', 'ArrowUp', 'ArrowDown'].includes(key)) {
            const step = key === 'j' || key === 'ArrowDown' ? 1 : -1;
            const next = visible[index + step];
            if (next) w.projectIndex = w.projects.indexOf(next);
        } else {
            return false;
        }

        w.focus('main');
        tick().then(() => manager?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' }));
        return true;
    }

    function navigateSuggestions(key: string) {
        const last = suggestions.length - 1;
        if (key === 'ArrowDown' || key === 'j') {
            suggestion = Math.min(last, suggestion + 1);
        } else if (key === 'ArrowUp' || key === 'k') {
            suggestion = Math.max(-1, suggestion - 1);
        } else if (key === 'Home') {
            suggestion = -1;
        } else if (key === 'End') {
            suggestion = last;
        } else if (key === 'Enter') {
            if (suggestion < 0) {
                searchPapers();
            } else {
                runSuggestion(suggestions[suggestion].query);
            }
            return true;
        } else {
            return false;
        }

        tick().then(() => list.querySelector('.suggestions .selected')?.scrollIntoView({ block: 'nearest' }));
        return true;
    }

    function browseFromQueue() {
        w.showCollection(w.saved.length ? 'Saved papers' : 'Browse');
    }

    export function key(key: string) {
        if (abstract) {
            if (key === 'Escape' || key === 'b') {
                abstract = false;
                w.focus('main');
            } else if (key === 'y' && current) w.actionFor(current.id, 'cite');
            return key !== 'Tab';
        }
        if (key === 'r' && canFindRecent && searchDraft === undefined && !editingFilter) {
            w.dialog = 'recent-papers';
            return true;
        }
        if (browsing && tree.key(key)) return true;
        if (browsing && key === 'Tab') {
            switchPane();
            return true;
        }
        if (browsing && key === 'u') {
            w.dialog = 'providers';
            return true;
        }
        if (key === 'Escape') {
            if (!browsing && w.search) {
                filterPapers('');
            } else if (w.tabIds.length) {
                w.openPaper(w.activeId);
            } else {
                w.focus('tree');
            }
            return true;
        }

        if (choosing) return manageProject(key);

        if (notebook) {
            if (key === 'e') editor.focus();
            else if (key === 'p') showNotes = !showNotes;
            else return false;
            return true;
        }

        if (browsing && key === 'f') {
            tree.focusFilter();
            return true;
        }

        if (browsing && key === 'g') {
            chooseSubject();
            return true;
        }

        if (browsing && key === 'x') {
            filterPapers('');
            return true;
        }

        if (browsing && key === 'd') {
            subjectPane = false;
            w.publicationWindow = (w.publicationWindow + 1) % windows.length;
            selectAfterFilter();
            w.focus('main');
            return true;
        }

        if (key === '/' && !emptyCollection) {
            searchPapers();
            return true;
        }

        if (browsing && subjectPane) return false;
        if (idle && navigateSuggestions(key)) {
            return true;
        }

        if (key === 's' && browsing) {
            sortFeed();
            return true;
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

        if (emptyCollection) {
            if (multipleTabs && key === (openPaper ? 't' : 's')) {
                w.dialog = 'open-papers';
                return true;
            }

            if (key === 'Enter' && !notes) {
                if (queue) {
                    browseFromQueue();
                } else {
                    w.showCollection('Browse');
                }
                return true;
            }

            if (notes && key === 'b') {
                w.showCollection('Browse');
                return true;
            }

            if (notes && key === 'n') {
                if (openPaper) {
                    open(openPaper.id);
                } else {
                    w.showCollection('Manage projects');
                    manageProject('n');
                }
                return true;
            }

            if (!notes && key === 's' && openPaper) {
                if (queue) {
                    w.toggleQueue(openPaper.id);
                } else {
                    w.toggleSaved(openPaper.id);
                }
                return true;
            }
        }

        if (!current && queue && key === 'Enter' && !w.search) {
            browseFromQueue();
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
            case 'o':
                if (queue || !w.queue.includes(current.id)) return false;
                w.selectedId = current.id;
                w.showCollection('Reading queue');
                break;
            case 'm':
                if (!inbox) {
                    return false;
                }
                w.toggleRead(current.id);
                w.focus('main');
                break;
            case 'y':
                if (notes) return false;
                w.actionFor(current.id, 'cite');
                break;
            case 'a':
                w.actionFor(current.id);
                break;
            case 'b':
                if (browsing) {
                    abstract = true;
                    w.focus('main');
                } else w.actionFor(current.id, 'paper');
                break;
            case 'x':
                if (queue) {
                    w.toggleQueue(current.id);
                    w.focus('main');
                } else if (project) {
                    w.actionFor(current.id, 'remove-member');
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

<div class={['collection', { browsing }]}>
    <div class="collection-title">
        {#if browsing}
            <Search size={16} />
        {:else if w.collection === 'Saved papers'}
            <Bookmark size={16} fill="currentColor" />
        {:else if choosing || project || notebook}
            <Folder size={16} fill="currentColor" />
        {/if}
        <span>
            {project || notebook ? w.project.name + (notebook ? ' / Notebook' : ' / Papers') : w.collection}
        </span>
        {#if choosing}
            <span class="muted">{w.managerProjects.length} {w.showArchived ? 'archived' : 'active'}</span>
            <button class="accent" onclick={() => manageProject('n')}><kbd>n</kbd> New project</button>
        {:else if !notebook}
            {#if !browsing}
                <span class="muted">{results.length} {results.length === 1 ? 'paper' : 'papers'}</span>
            {/if}
            {#if browsing}
                <button class="small-subjects" onclick={switchPane}>
                    <kbd>Tab</kbd>
                    {subjectPane ? 'Papers' : 'Subjects'}
                </button>
                <button class="provider" onclick={() => key('u')}>
                    <kbd>u</kbd> <span>{w.provider} ▾</span>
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
        <div class={['simple-list', { ruled: firstProject }]} bind:this={manager}>
            {#each w.managerProjects as entry}
                <button
                    aria-current={entry === w.project ? 'true' : undefined}
                    onclick={() => {
                        w.projectIndex = w.projects.indexOf(entry);
                        w.focus('main');
                    }}
                    ondblclick={() => manageProject('Enter')}
                >
                    <Folder size={16} fill="currentColor" />
                    <span>
                        {entry.name}<br /><small>
                            {entry.ids.length}
                            {entry.ids.length === 1 ? 'paper' : 'papers'}
                        </small>
                    </span>
                </button>
            {:else}
                {#if firstProject}
                    <div class="invitation">
                        <img src={projectsArt} alt="" />
                        <div>
                            <strong>No active projects</strong>
                            <button class="first-paper" onclick={() => manageProject('n')}>
                                <kbd>n</kbd> <strong>New project</strong>
                            </button>
                        </div>
                    </div>
                {:else}
                    <p class="muted">{w.showArchived ? 'No archived projects' : 'No active projects'}</p>
                {/if}
            {/each}
        </div>
    {:else if notebook}
        <textarea
            aria-label="Project notebook"
            bind:this={editor}
            value={w.project.notebook ?? ''}
            oninput={(event) => (w.project.notebook = event.currentTarget.value)}></textarea>
        {#if showNotes}
            <div class="simple-list">
                {#each w.project.ids.filter((id) => w.readings[id].note.trim()) as id}
                    <button
                        onclick={() => {
                            w.openPaper(id);
                            w.showSide('Notes');
                        }}
                    >
                        <span>{paperById(id).shortTitle}<br />{w.readings[id].note}</span>
                    </button>
                {:else}
                    <p>No paper notes</p>
                {/each}
            </div>
        {/if}
    {:else}
        <div class="results">
            {#if browsing}
                <SubjectTree
                    bind:this={tree}
                    bind:active={subjectPane}
                    bind:editing={editingFilter}
                    choose={chooseSubject}
                    {searchPapers}
                />
            {/if}
            <div
                class={['papers', { inactive: browsing && subjectPane }]}
                onfocusin={() => (subjectPane = false)}
            >
                {#if browsing}
                    <div class="feed-order muted">
                        <button onclick={sortFeed} disabled={!canSortFeed}>
                            <kbd>s</kbd>
                            {w.feedSort}
                        </button>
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
                    <div class="column-title"><FileText size={13} /> All subjects</div>
                {/if}
                {#if abstract && current}
                    <div class="abstract">
                        <p class="accent">Abstract</p>
                        <p>{current.title}</p>
                        <p class="muted">{current.authors.join(', ')} {current.published}</p>
                        {#if current.sample}<p>Fictional sample</p>{/if}
                        <p>{current.summary}</p>
                    </div>
                {/if}
                <div class={['filter', { concealed: abstract }]}>
                    {#if emptyCollection}
                        <kbd>/</kbd>
                    {:else}
                        <Search size={15} />
                    {/if}
                    <input
                        {placeholder}
                        data-paper-search={browsing ? true : undefined}
                        aria-label={notes ? 'Search notes' : 'Search papers'}
                        type="text"
                        value={searchDraft ?? w.search}
                        disabled={emptyCollection}
                        bind:this={search}
                        onfocus={() => {
                            suggestion = -1;
                            if (browsing) {
                                searchDraft = w.titleDraft ?? w.search;
                                w.titleDraft = undefined;
                            }
                        }}
                        onblur={() => (searchDraft = undefined)}
                        onkeydown={searchKey}
                        oninput={(event) => {
                            if (browsing) searchDraft = event.currentTarget.value;
                            else filterPapers(event.currentTarget.value);
                        }}
                    />
                    {#if searchDraft ?? w.search}
                        <button
                            aria-label="Clear search"
                            onmousedown={(event) => event.preventDefault()}
                            onclick={() => {
                                if (searchDraft !== undefined) {
                                    searchDraft = '';
                                    return;
                                }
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
                <div class={['paper-list', { concealed: abstract, ruled: emptyCollection }]} bind:this={list}>
                    {#each results as paper, position (paper.id)}
                        {const upcoming = $derived(queue && position >= startedCount)}
                        {#if queue && position === 0 && startedCount}
                            <div class="queue-heading">
                                Continue reading <span class="muted">{startedCount}</span>
                            </div>
                        {/if}
                        {#if queue && position === startedCount}
                            <div class="queue-heading">
                                Up next <span class="muted">{results.length - startedCount}</span>
                            </div>
                        {/if}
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
                                {#if upcoming}
                                    <span class="muted">{position - startedCount + 1}.</span>
                                {:else if !browsing && !inbox && !project && !paper.sample}
                                    <img
                                        src={'/papers/covers/' + paper.id + '.webp'}
                                        alt=""
                                        width="200"
                                        height="258"
                                    />
                                {/if}
                                <span class="row-title">
                                    <span class="title-text">
                                        {#if paper.sample}<span class="accent">
                                                Sample&nbsp;
                                            </span>{/if}{paper.title}
                                    </span>
                                    <span class="metadata">
                                        <span class="authors" title={paper.authors.join(', ')}>
                                            {paper.authors[0]}{paper.authors.length > 1 ? ' et al.' : ''}
                                        </span>
                                        {#if !browsing && !inbox}<span class="muted">{paper.pmcid}</span>{/if}
                                        <time class="muted" datetime={paper.published}>
                                            {paper.published}
                                        </time>
                                    </span>
                                    {#if notes}
                                        <span class="note">{w.readings[paper.id].note}</span>
                                    {:else}
                                        {#if !browsing}<small class="accent">
                                                {paper.subjects.join('  ')}
                                            </small>{/if}
                                        {#if upcoming}
                                            <small class="muted">Page {w.readings[paper.id].page}</small>
                                        {:else if project && w.finished.includes(paper.id)}
                                            <small class="muted">Finished</small>
                                        {:else if saved || queue}
                                            <span class="progress muted">
                                                <span class="track">
                                                    <span style:width={progress(paper) + '%'}></span>
                                                </span>
                                                {progress(paper)}%{progress(paper) === 100 ? ' ✓' : ''}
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
                            {#if idle}
                                <p class="muted">Choose a subject or search papers</p>
                                {#if searchDraft === undefined && !editingFilter}
                                    <div class="suggestions">
                                        <img src={browseArt} alt="" />
                                        <div>
                                            {#each suggestions as item, index (item.query)}
                                                {#if index === w.recentSearches.length}
                                                    <strong>Suggested searches</strong>
                                                {:else if index === 0}
                                                    <strong>Recent searches</strong>
                                                {/if}
                                                <button
                                                    class={{ selected: !subjectPane && suggestion === index }}
                                                    onclick={() => runSuggestion(item.query)}
                                                >
                                                    {item.label}
                                                </button>
                                            {/each}
                                            {#if canFindRecent}
                                                <button onclick={() => key('r')}>
                                                    <kbd>r</kbd> Find a recent paper…
                                                </button>
                                            {/if}
                                        </div>
                                    </div>
                                {/if}
                            {:else if browsing && w.provider !== 'All providers' && !browseResults().length}
                                <p>No {w.provider} papers in this sample.</p>
                            {:else if browsing && days}
                                <p>No sample papers in the last {days} days.</p>
                            {:else if w.search}
                                <p>No matches for “{w.search}”.</p>
                            {:else if browsing}
                                <p>No sample papers in this subject.</p>
                            {:else if project}
                                <p>No papers in this project</p>
                                <button class="accent" onclick={() => key('+')}>+ Browse saved papers</button>
                            {:else if emptyCollection}
                                <div class="invitation">
                                    <img src={invitation.art} alt="" />
                                    <div>
                                        <strong>{invitation.title}</strong>
                                        {#if openPaper}
                                            <p class="muted">{openPaper.title}</p>
                                            <button
                                                class="first-paper"
                                                onclick={() => key(notes ? 'n' : 's')}
                                            >
                                                <kbd>{notes ? 'n' : 's'}</kbd> <strong>{paperAction}</strong>
                                            </button>
                                        {:else if multipleTabs}
                                            <p class="muted">{w.tabIds.length} papers open</p>
                                            <button class="first-paper" onclick={() => key('s')}>
                                                <kbd>s</kbd>
                                                <strong>
                                                    {queue
                                                        ? 'Choose a paper to queue…'
                                                        : 'Choose a paper to bookmark…'}
                                                </strong>
                                            </button>
                                        {/if}
                                        <button
                                            class={{ 'first-paper': !openPaper && !multipleTabs }}
                                            onclick={() => key(notes ? 'b' : 'Enter')}
                                        >
                                            <kbd>{notes ? 'b' : 'Enter'}</kbd>
                                            <strong>
                                                {queue && w.saved.length
                                                    ? 'Browse saved papers'
                                                    : 'Browse papers'}
                                            </strong>
                                        </button>
                                        {#if canFindRecent}
                                            <button onclick={() => key('r')}>
                                                <kbd>r</kbd> Find a recent paper…
                                            </button>
                                        {:else if multipleTabs && openPaper}
                                            <button onclick={() => key('t')}>
                                                <kbd>t</kbd> Choose another paper…
                                            </button>
                                        {:else if notes && !openPaper}
                                            <button onclick={() => key('n')}><kbd>n</kbd> New project</button>
                                        {/if}
                                    </div>
                                </div>
                            {:else if queue}
                                <p>No papers in the queue</p>
                                {#if !w.saved.length}
                                    <button class="first-paper" onclick={browseFromQueue}>
                                        <kbd>Enter</kbd> <strong>Browse papers</strong>
                                    </button>
                                {/if}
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
            {#if browsing && current}
                <aside class="discovery-preview"><PaperPreview paper={current} /></aside>
            {/if}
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
        {#if choosing}
            {#if firstProject || (w.managerProjects.length && !w.showArchived)}
                <button disabled={firstProject} onclick={() => manageProject('Enter')}>
                    <kbd>Enter</kbd> Open project
                </button>
            {/if}
            <button disabled={firstProject} onclick={() => manageProject('f')}>
                <kbd>f</kbd>
                {w.showArchived ? 'Show active' : 'Show archived'}
            </button>
            {#if firstProject || w.managerProjects.length}
                <button disabled={firstProject} onclick={() => manageProject('a')}>
                    <kbd>a</kbd> Actions
                </button>
            {/if}
        {:else if notebook}
            <button onclick={() => key('e')}><kbd>e</kbd> Edit</button>
            <button onclick={() => key('p')}><kbd>p</kbd> Paper notes</button>
        {:else if abstract && current}
            <button onclick={() => key('Escape')}><kbd>Esc</kbd> Papers</button>
            <button onclick={() => key('y')}><kbd>y</kbd> Cite</button>
        {:else if browsing && editingFilter}
            <button onmousedown={(event) => event.preventDefault()} onclick={() => tree.key('Enter')}>
                <kbd>Enter</kbd> Apply
            </button>
        {:else if browsing && searchDraft !== undefined}
            <button
                onmousedown={(event) => event.preventDefault()}
                onclick={() => {
                    filterPapers((searchDraft ?? w.search).trim());
                    w.focus('main');
                }}
            >
                <kbd>Enter</kbd> Apply
            </button>
        {:else if browsing && subjectPane}
            <button class="choose" onclick={() => tree.key('Enter')}>
                <kbd>Enter</kbd> <strong>Choose</strong>
            </button>
            {#if tree?.canStar()}
                <button onclick={() => tree.key('s')}>
                    <kbd>s</kbd>
                    {tree.starred() ? 'Unstar' : 'Star'}
                </button>
            {/if}
            <button onclick={() => tree.focusFilter()}><kbd>f</kbd> Filter</button>
            <button onclick={() => tree.key('v')}><kbd>v</kbd> Lists</button>
        {:else if emptyCollection && notes}
            <button disabled><kbd>Enter</kbd> Open</button>
        {:else if emptyCollection || idle}
            {#if browsing}
                <button disabled><kbd>b</kbd> Abstract</button>
            {:else}
                {#if queue}
                    <button disabled><kbd>f</kbd> Finish</button>
                {/if}
                <button disabled><kbd>x</kbd> Remove</button>
            {/if}
            <button disabled><kbd>a</kbd> Actions</button>
            <button disabled><kbd>y</kbd> Cite</button>
        {:else if queue && !current && !w.search && w.saved.length}
            <button onclick={browseFromQueue}><kbd>Enter</kbd> Browse saved papers</button>
        {:else if current}
            {const page = $derived(w.readings[current.id]?.page ?? 1)}
            <button onclick={() => open(current.id)}>
                <kbd>Enter</kbd>
                {(saved || queue || project) && page > 1 ? 'Resume p. ' + page : 'Open'}
            </button>
            {#if browsing}
                <button onclick={() => key('b')}><kbd>b</kbd> Abstract</button>
            {/if}
            {#if saved && w.queue.includes(current.id)}
                <button onclick={() => key('o')}><kbd>o</kbd> Open queue</button>
            {/if}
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
            {#if saved || queue || project || browsing}
                <button onclick={() => key('y')}><kbd>y</kbd> Cite</button>
            {/if}
        {/if}
        {#if w.tabIds.length && !browsing}
            <button onclick={() => key('Escape')}><kbd>Esc</kbd> Back</button>
        {/if}
    </div>
</div>

<style>
    .filter input:disabled,
    .filter kbd {
        opacity: 0.45;
    }

    .ruled {
        border-top: 1px solid var(--line);
    }

    .collection {
        height: 100%;
        display: flex;
        flex-direction: column;
        container-type: inline-size;
        padding: 1.3em 1.5em 0;
    }

    .collection-title,
    .simple-list button,
    .filter,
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

    .browsing .feed-order,
    .browsing .column-title,
    .active-subject {
        flex: none;
        height: 2em;
        min-height: 0;
        margin: 0;
        gap: 0.6ch;
    }
    .browsing .column-title,
    .active-subject {
        margin: 0.65em 0 1.2em;
    }
    .browsing .filter {
        min-height: 42px;
        max-width: 52ch;
        margin-bottom: 1.7em;
    }
    .browsing .empty {
        margin: 0;
    }
    .browsing .papers {
        gap: 0;
    }
    .provider {
        display: flex;
        align-items: center;
        white-space: nowrap;
    }
    .provider span {
        padding: 0 1ch;
        color: var(--text);
        background: #354c66;
        font-weight: 700;
    }
    .choose strong,
    .first-paper strong {
        padding: 0 1ch;
        background: #a6da70;
        color: #080808;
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

    .filter button {
        display: grid;
        place-items: center;
        width: 34px;
        height: 36px;
        flex: none;
    }

    .queue-heading {
        color: var(--cyan);
        padding: 0.65em 1em;
        font-weight: 700;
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

    .abstract {
        overflow: auto;
        white-space: normal;
    }
    .abstract p {
        margin-bottom: 1em;
    }
    .browsing .open-paper {
        padding: 0.45em 1ch;
        line-height: 1.3;
    }
    .browsing .title-text {
        display: -webkit-box;
        -webkit-box-orient: vertical;
        -webkit-line-clamp: 3;
        line-clamp: 3;
        overflow: hidden;
    }
    .discovery-preview {
        width: 24%;
        min-width: 0;
        padding-top: 2.65em;
        overflow: hidden;
    }
    @container (max-width:925px) {
        .discovery-preview {
            display: none;
        }
    }
    .collection .concealed {
        display: none;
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

    textarea {
        flex: 1;
        resize: none;
        color: inherit;
        background: transparent;
        padding: 1em;
        font: inherit;
        border: 1px solid var(--line);
    }
    .simple-list button[aria-current] {
        background: var(--select);
        box-shadow: inset 2px 0 var(--cyan);
        color: var(--cyan);
    }
    .simple-list small {
        color: var(--meta);
        font-size: inherit;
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

    .suggestions {
        display: flex;
        align-items: center;
        justify-content: center;
        gap: 5ch;
        margin-top: 3em;
    }

    .suggestions strong {
        display: block;
        margin-top: 1em;
    }
    .suggestions button {
        max-width: 32ch;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
        display: block;
        padding: 0 1ch;
        text-align: left;
        margin-top: 0.4em;
    }

    .suggestions .selected {
        color: var(--cyan);
        background: var(--select);
        box-shadow: inset 2px 0 var(--cyan);
    }

    .invitation {
        display: flex;
        align-items: center;
        justify-content: center;
        gap: 5ch;
        min-height: 18em;
    }
    .invitation div {
        max-width: 40ch;
    }
    .invitation button {
        display: block;
        margin-top: 1em;
    }
    .invitation img,
    .suggestions img {
        width: 18ch;
        flex: none;
    }
    @container (max-width: 880px) {
        .suggestions img {
            display: none;
        }
    }
    @container (max-width: 580px) {
        .invitation {
            flex-direction: column;
            gap: 1em;
        }
        .invitation img {
            width: 13ch;
        }
    }

    @container (max-width: 720px) {
        .small-subjects {
            display: block;
        }

        .papers.inactive {
            display: none;
        }
        .small-subjects {
            white-space: nowrap;
            color: var(--meta);
        }
        .collection-title .provider {
            margin-left: 1ch;
        }
        .browsing .collection-title {
            gap: 0.5ch;
        }
    }

    @container (max-width: 345px) {
        .browsing .collection-title {
            font-size: 0.91em;
            gap: 0.1ch;
        }
        .small-subjects kbd {
            display: none;
        }
    }
    @container (max-width: 460px) {
        .choose strong {
            display: none;
        }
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
            grid-column: 1;
            max-width: 100%;
        }

        .metadata time {
            grid-column: 2;
            grid-row: 1;
        }
        .metadata span.muted {
            grid-column: 1 / -1;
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
