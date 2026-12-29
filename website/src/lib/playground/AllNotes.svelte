<script lang="ts">
    import { FileText, SquarePen } from '@lucide/svelte';
    import { onDestroy, tick } from 'svelte';
    import { useWorkspace } from './workspace.svelte';

    import notesArt from '../../../../app/assets/empty/notes.png';

    const w = useWorkspace();
    const now = Date.now();
    let query = $state('');
    let searching = $state(false);
    let input = $state<HTMLInputElement>();
    let applied = '';
    let editor = $state<HTMLTextAreaElement>();
    let list = $state<HTMLDivElement>();
    let selected = $state('');
    let kind = $state('All types');
    let project = $state('');
    let subject = $state('');
    let newest = $state(true);
    let draft = $state('');
    let editing = $state(false);

    function words(text: string) {
        return text.trim().split(/\s+/).filter(Boolean).length;
    }

    const notes = $derived(
        [
            ...w.noted.map((paper) => ({
                id: paper.id,
                title: paper.title,
                text: w.readings[paper.id].note,
                codes: paper.subjects,
                book: -1
            })),
            ...w.projects
                .map((entry, book) => ({
                    id: 'book-' + book,
                    title: entry.name,
                    text: entry.notebook ?? '',
                    codes: [] as string[],
                    book
                }))
                .filter((entry) => entry.text.trim() && !w.projects[entry.book].archived)
        ].map((note, index) => ({
            ...note,
            time: w.noteEdited[note.id] ?? now - (index * 19 * 60 + 6) * 60_000
        }))
    );
    type Note = (typeof notes)[number];

    const empty = $derived(notes.length === 0);
    const multipleTabs = $derived(w.tabIds.length > 1);
    const paper = $derived(w.invitationPaper);
    const subjects = $derived([...new Set(notes.flatMap((note) => note.codes))]);
    const visible = $derived(
        notes
            .filter((note) => {
                if (kind === 'Paper notes' && note.book >= 0) return false;
                if (kind === 'Notebooks' && note.book < 0) return false;
                if (subject && !note.codes.includes(subject)) return false;
                if (project) {
                    const index = Number(project);
                    const matches =
                        note.book < 0 ? w.projects[index].ids.includes(note.id) : note.book === index;
                    if (!matches) return false;
                }
                return (note.title + ' ' + note.text).toLowerCase().includes(query.trim().toLowerCase());
            })
            .sort((a, b) => (newest ? b.time - a.time : a.time - b.time))
    );
    const current = $derived(visible.find((note) => note.id === selected) ?? visible[0]);
    const count = $derived(visible.reduce((n, note) => n + words(note.text), 0));

    function day(time: number) {
        const date = new Date(time);
        const today = new Date(now);
        if (date.toDateString() === today.toDateString()) return 'Today';
        today.setDate(today.getDate() - 1);
        if (date.toDateString() === today.toDateString()) return 'Yesterday';
        return date.toLocaleDateString('en-US', { month: 'short', day: 'numeric' });
    }

    function age(time: number) {
        const minutes = Math.max(0, Math.floor((now - time) / 60_000));
        if (minutes < 1) return 'now';
        if (minutes < 60) return minutes + 'm';
        return minutes < 1440 ? Math.floor(minutes / 60) + 'h' : Math.floor(minutes / 1440) + 'd';
    }

    function choose(note?: Note) {
        selected = note?.id ?? '';
        w.focus('main');
        tick().then(() => list?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' }));
    }

    function edit(note: Note) {
        selected = note.id;
        draft = note.text;
        editing = true;
        tick().then(() => editor?.focus());
    }

    function save() {
        if (!editing || !current) return;
        editing = false;
        const note = current;
        if (draft !== note.text) {
            if (note.book >= 0) w.projects[note.book].notebook = draft;
            else {
                w.readings[note.id].note = draft;
                w.record('Edited note — ' + note.title, note.id);
            }
            w.noteEdited[note.id] = Date.now();
        }
    }

    // WebKit can remove the focused editor without firing blur on a prefix shortcut.
    onDestroy(save);

    export function hasActiveFilter() {
        return editing || searching || !!query;
    }

    function invitationKey(key: string) {
        if (key === 'b') {
            w.showCollection('Browse');
            return true;
        }

        if (multipleTabs && key === (paper ? 't' : 'n')) {
            w.dialog = 'open-papers';
            return true;
        }

        if (key !== 'n') {
            return false;
        }

        if (paper) {
            w.openPaper(paper.id);
            w.showSide('Notes');
        } else {
            w.showCollection('Manage projects');
            w.dialog = 'project-name';
        }
        return true;
    }

    export function key(key: string) {
        if (empty && key !== 'Escape') {
            return invitationKey(key);
        }

        const index = visible.indexOf(current);
        switch (key) {
            case 'ArrowDown':
            case 'j':
                choose(visible[Math.min(index + 1, visible.length - 1)]);
                break;
            case 'ArrowUp':
            case 'k':
                choose(visible[Math.max(index - 1, 0)]);
                break;
            case 'Home':
                choose(visible[0]);
                break;
            case 'End':
                choose(visible.at(-1));
                break;
            case 'Enter':
                if (current) edit(current);
                break;
            case 'p':
                if (!current) break;
                if (current.book < 0) w.openPaper(current.id);
                else {
                    w.projectIndex = current.book;
                    w.showCollection('Notebook');
                }
                break;
            case '/':
                applied = query;
                searching = true;
                tick().then(() => input?.focus());
                break;
            case 't':
                kind =
                    kind === 'All types' ? 'Paper notes' : kind === 'Paper notes' ? 'Notebooks' : 'All types';
                choose();
                break;
            case 's':
                subject = subjects[subjects.indexOf(subject) + 1] ?? '';
                choose();
                break;
            case 'r':
                newest = !newest;
                choose();
                break;
            case 'Escape':
                if (editing) save();
                else if (searching || query) {
                    query = '';
                    searching = false;
                } else {
                    w.focus('tree');
                    break;
                }
                choose(current);
                break;
            default:
                return false;
        }
        return true;
    }
</script>

<div class={['shelf', { editing }]}>
    {#if editing}<div class="shelf-title">{current.title}</div>{/if}
    <div class="shelf-title heading">
        <SquarePen size={15} /> All notes
        <span class="muted">
            {visible.length}
            {visible.length === 1 ? 'note' : 'notes'} &nbsp;{count} words
        </span>
        {#if searching}
            <input
                bind:this={input}
                aria-label="Search notes"
                bind:value={query}
                onkeydown={(e) => {
                    if (e.key === 'Enter' || e.key === 'Escape') {
                        e.preventDefault();
                        if (e.key === 'Escape') query = applied;
                        searching = false;
                        choose(current);
                    }
                }}
            />
        {:else}
            <button disabled={empty} onclick={() => key('/')}><kbd>/</kbd> {query || 'Search'}</button>
        {/if}
    </div>
    <div class="shelf-filters">
        <label>
            <kbd>t</kbd><select
                disabled={empty}
                aria-label="Note type"
                class="choice"
                bind:value={kind}
                onchange={() => choose()}
            >
                <option>All types</option><option>Paper notes</option><option>Notebooks</option>
            </select>
        </label>
        <select
            disabled={empty}
            aria-label="Filter notes by project"
            bind:value={project}
            onchange={() => choose()}
        >
            <option value="">All projects</option>
            {#each w.projects as entry, i}{#if !entry.archived}<option value={String(i)}>
                        {entry.name}
                    </option>{/if}{/each}
        </select>
        <label>
            <kbd>s</kbd><select
                disabled={empty}
                aria-label="Filter notes by subject"
                class="choice"
                bind:value={subject}
                onchange={() => choose()}
            >
                <option value="">All subjects</option>{#each subjects as code}<option>{code}</option>{/each}
            </select>
        </label>
        <button disabled={empty} onclick={() => key('r')}>
            <kbd>r</kbd> Recently edited {newest ? '↓' : '↑'}
        </button>
    </div>
    {#if empty}
        <div class="invitation">
            <img src={notesArt} alt="" />
            <div>
                <strong>No notes yet</strong>
                {#if paper}
                    <p class="muted">{paper.title}</p>
                    <button class="first-paper" onclick={() => key('n')}>
                        <kbd>n</kbd> <strong>Write a note</strong>
                    </button>
                {:else if multipleTabs}
                    <p class="muted">{w.tabIds.length} papers open</p>
                    <button class="first-paper" onclick={() => key('n')}>
                        <kbd>n</kbd> <strong>Choose a paper for a note…</strong>
                    </button>
                {/if}
                <button class={{ 'first-paper': !w.tabIds.length }} onclick={() => key('b')}>
                    <kbd>b</kbd> <strong>Browse papers</strong>
                </button>
                {#if !w.tabIds.length}
                    <button onclick={() => key('n')}><kbd>n</kbd> New project</button>
                {:else if multipleTabs && paper}
                    <button onclick={() => key('t')}><kbd>t</kbd> Choose another paper…</button>
                {/if}
            </div>
        </div>
    {:else}
        <div class="split">
            <div class="entries" bind:this={list}>
                {#each visible as note, index (note.id)}
                    {const label = $derived(day(note.time))}
                    {#if !index || day(visible[index - 1].time) !== label}
                        <div class={['day muted', { today: label === 'Today' }]}>{label}</div>
                    {/if}
                    <button
                        aria-current={current === note ? 'true' : undefined}
                        onclick={() => choose(note)}
                        ondblclick={() => edit(note)}
                        onkeydown={(e) => {
                            if (e.key === 'Enter') {
                                e.preventDefault();
                                edit(note);
                            }
                        }}
                    >
                        <FileText size={14} />
                        <b>{note.title}</b><time class="muted">{age(note.time)}</time>
                        <span class="muted">{note.text.replace(/^#+\s*/, '').split('\n')[0]}</span>
                        <span>
                            {note.book < 0 ? 'Paper' : 'Notebook'} &nbsp;<span class="muted">
                                {words(note.text)} words
                            </span>
                        </span>
                    </button>
                {:else}<p>No matching notes</p>{/each}
            </div>
            <div class="note-preview">
                {#if current}
                    {#if editing}
                        <textarea
                            aria-label={current.book < 0 ? 'Paper notes' : 'Project notebook'}
                            bind:this={editor}
                            bind:value={draft}
                            onblur={save}
                            onkeydown={(e) => {
                                if (e.key === 'Escape') {
                                    e.preventDefault();
                                    key('Escape');
                                }
                            }}></textarea>
                    {:else}
                        {#each current.text.split('\n') as line}
                            <div>
                                {#if /^#+\s/.test(line)}<mark>
                                        {line.replace(/^#+\s+/, '')}
                                    </mark>{:else}{line || '\u00a0'}{/if}
                            </div>
                        {/each}
                    {/if}
                {/if}
            </div>
        </div>
    {/if}
    <div class="pane-footer">
        {#if empty}
            <button disabled><kbd>Enter</kbd> Edit</button>
            <button disabled><kbd>p</kbd> Paper</button>
            <button disabled><kbd>o</kbd> Notebook</button>
        {:else if current}
            {#if editing}<button onpointerdown={(e) => e.preventDefault()} onclick={() => key('Escape')}>
                    <kbd>Esc</kbd> Back
                </button>
            {:else}
                <button onclick={() => key('Enter')}><kbd>Enter</kbd> <strong>Edit</strong></button>
                <button onclick={() => key('p')}>
                    <kbd>p</kbd>
                    {current.book < 0 ? 'Paper' : 'Notebook'}
                </button>
            {/if}
        {/if}
    </div>
</div>

<style>
    .invitation {
        flex: 1;
        min-height: 0;
        overflow: auto;
        overflow-wrap: anywhere;
    }
    .shelf-filters label:has(select:disabled),
    .shelf-filters > select:disabled {
        opacity: 0.45;
    }
    .shelf.editing .heading,
    .shelf.editing .shelf-filters,
    .editing .entries {
        display: none;
    }
    .editing .split {
        display: flex;
    }
    .editing .note-preview {
        flex: 1;
        padding: 0;
    }
    .shelf-title input,
    .shelf-title button {
        max-width: 36%;
        overflow: hidden;
        text-overflow: ellipsis;
        margin-left: auto;
    }
    .shelf-filters button {
        margin-left: auto;
    }
    select {
        color: inherit;
        background: black;
        font: inherit;
        border: 0;
        max-width: 19ch;
        min-height: 26px;
    }
    .split {
        display: grid;
        grid-template-columns: 1fr 1fr;
        flex: 1;
        min-height: 0;
        margin: 0.7em 0;
    }
    .entries,
    .note-preview {
        overflow: auto;
        min-width: 0;
        scrollbar-width: thin;
    }
    .entries {
        padding-right: 0.35ch;
        border-right: 1px solid var(--line);
    }
    .entries button {
        display: grid;
        grid-template-columns: 2ch minmax(0, 1fr) auto;
        padding: 0.15em 1ch;
        width: 100%;
        text-align: left;
        align-items: center;
        margin-bottom: 1em;
        column-gap: 0.5ch;
    }
    .entries button[aria-current] {
        background: var(--select);
    }
    .entries b,
    .entries button > span {
        overflow: hidden;
        white-space: nowrap;
        text-overflow: ellipsis;
    }
    .entries button > span {
        grid-column: 2/4;
    }
    .entries button > span:last-child,
    .entries :global(svg) {
        color: var(--lavender);
    }
    .day {
        display: flex;
        align-items: center;
        gap: 2ch;
        text-transform: uppercase;
    }
    .day.today {
        margin-bottom: 1lh;
    }
    .day.today:first-child {
        margin-top: 1lh;
    }
    .day:after {
        content: '';
        flex: 1;
        background: var(--line);
        height: 1px;
    }
    .note-preview {
        padding-left: 2ch;
        overflow-wrap: anywhere;
        white-space: pre-wrap;
    }
    mark {
        color: white;
        background: #5857ed;
        padding: 0 1ch;
        font-weight: 700;
    }
    textarea {
        width: 100%;
        height: 100%;
        font: inherit;
        color: inherit;
        background: black;
        resize: none;
    }
    @container (width > 650px) {
        .shelf:not(.editing) .entries:has(> .day:first-child) + .note-preview {
            padding-top: 1lh;
        }
        .shelf:not(.editing) .entries:has(> .day.today:first-child) + .note-preview {
            padding-top: 3lh;
        }
    }
    @container (max-width:650px) {
        .split {
            grid-template-columns: 1fr;
            grid-template-rows: 55% 45%;
        }
        .entries {
            border: 0;
            border-bottom: 1px solid var(--line);
        }
        .note-preview {
            padding: 0.6em 0.5ch 0;
        }
        .shelf-title .muted {
            font-size: 0.85em;
            margin: 0;
        }
        .shelf-filters button {
            margin: 0;
        }
        select {
            max-width: 17ch;
        }
    }
</style>
