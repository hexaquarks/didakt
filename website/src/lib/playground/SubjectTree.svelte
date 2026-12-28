<script lang="ts">
    import { Search, Star, Tag } from '@lucide/svelte';
    import { onMount, tick } from 'svelte';
    import { available, subjectRows } from './catalog';
    import { useWorkspace } from './workspace.svelte';

    let {
        active = $bindable(),
        editing = $bindable(),
        choose,
        searchPapers
    }: {
        active: boolean;
        editing: boolean;
        choose: (code: string, keyboard: boolean) => void;
        searchPapers: () => void;
    } = $props();

    const w = useWorkspace();
    let filter: HTMLInputElement;
    let branches: HTMLDivElement;
    let draft = $state('');
    let restoredCursor = '';
    let restoredScroll = 0;
    let draftScroll = 0;
    let interactingWithResults = false;
    const positions = { all: { code: '', scroll: 0 }, favorites: { code: '', scroll: 0 } };
    let query = $derived(editing ? draft : w.subjectFilter);
    let tree = $derived(
        subjectRows(w.expandedSubjects, query, w.favoritesOnly ? w.following : undefined, w.provider)
    );
    let selected = $derived(
        (editing ? undefined : tree.entries.find((row) => row.code === w.subjectCursor)) ?? tree.preferred
    );
    let index = $derived(selected ? tree.entries.indexOf(selected) : -1);
    let filtered = $derived(Boolean(query.trim()));

    onMount(() => {
        branches.scrollTop = w.subjectScroll;
        if (!w.subjectScroll && w.subjectCursor) reveal();
    });

    export function reveal() {
        const current = branches?.querySelector<HTMLElement>('.cursor');
        if (!current) return;
        const viewport = branches.getBoundingClientRect();
        const rect = current.getBoundingClientRect();
        if (rect.top < viewport.top) branches.scrollTop += rect.top - viewport.top;
        else if (rect.bottom > viewport.bottom) branches.scrollTop += rect.bottom - viewport.bottom;
    }

    function move(position: number) {
        const row = tree.entries[Math.min(tree.entries.length - 1, Math.max(0, position))];
        if (!row) return;
        w.subjectCursor = row.code;
        active = true;
        w.focus('main');
        tick().then(reveal);
    }

    function branch(code: string, expand: boolean) {
        w.subjectCursor = code;
        active = true;
        if (w.favoritesOnly || filtered) return;
        if (expand && !w.expandedSubjects.includes(code)) w.expandedSubjects.push(code);
        if (!expand) w.expandedSubjects = w.expandedSubjects.filter((item) => item !== code);
        w.focus('main');
        tick().then(reveal);
    }

    function select(keyboard: boolean) {
        if (!selected) return;
        if (available(selected, w.provider)) {
            choose(selected.code, keyboard);
        } else {
            branch(selected.code, !w.expandedSubjects.includes(selected.code));
        }
    }

    export function starred() {
        return Boolean(selected && w.following.includes(selected.code));
    }

    export function canStar() {
        return Boolean(selected && available(selected, w.provider));
    }

    function star(code: string) {
        const previous = tree.entries.findIndex((entry) => entry.code === code);
        active = true;
        const selectedFavorite = w.favoritesOnly && code === selected?.code;
        w.toggleSubject(code);
        if (selectedFavorite) move(previous);
        w.focus('main');
    }

    function showList(favorites: boolean) {
        active = true;
        if (w.favoritesOnly === favorites) return;
        const leaving = w.favoritesOnly ? positions.favorites : positions.all;
        leaving.code = selected?.code ?? '';
        leaving.scroll = branches.scrollTop;
        const returning = favorites ? positions.favorites : positions.all;
        w.favoritesOnly = favorites;
        w.subjectCursor = favorites && w.following.includes(leaving.code) ? leaving.code : returning.code;
        tick().then(() => {
            branches.scrollTop = returning.scroll;
            reveal();
        });
        w.focus('main');
    }

    function startFilter() {
        active = true;
        draftScroll = branches.scrollTop;
        draft = w.subjectFilter;
        editing = true;
    }

    export async function focusFilter() {
        active = true;
        await tick();
        filter.focus();
    }

    function applyFilter(value: string) {
        if (!w.subjectFilter && value) {
            restoredCursor = w.subjectCursor;
            restoredScroll = draftScroll;
        }
        w.subjectFilter = value;
        editing = false;
        w.subjectCursor = value ? (tree.preferred?.code ?? '') : restoredCursor;
        w.focus('main');
        tick().then(() => {
            branches.scrollTop = value ? 0 : restoredScroll;
            reveal();
        });
    }

    function filterKey(event: KeyboardEvent) {
        if (event.isComposing) return;
        if (event.key === 'Enter') {
            applyFilter(draft.trim());
        } else if (event.key === 'Escape' || event.key === 'Tab') {
            editing = false;
            tick().then(() => {
                branches.scrollTop = draftScroll;
                reveal();
            });
            if (event.key === 'Tab') searchPapers();
            else w.focus('main');
        } else if (event.ctrlKey && event.key === 'u') {
            draft = '';
        } else {
            return;
        }
        event.preventDefault();
    }

    function page(direction: number) {
        const rows = Array.from(branches.querySelectorAll<HTMLElement>('.subject'));
        const selectedRow = rows[index];
        if (!selectedRow) return;
        const target = selectedRow.getBoundingClientRect().top + direction * branches.clientHeight;
        const next = rows.findIndex((row) => row.getBoundingClientRect().bottom > target);
        branches.scrollTop += direction * branches.clientHeight;
        move(next === -1 ? rows.length - 1 : next);
    }

    export function key(key: string) {
        if (key === 'v') {
            showList(!w.favoritesOnly);
            return true;
        }
        if (!active) return false;
        switch (key) {
            case 'Escape':
                if (!w.subjectFilter) return false;
                applyFilter('');
                break;
            case 'Enter':
                if (editing) applyFilter(draft.trim());
                else select(true);
                break;
            case 'ArrowRight':
            case 'l':
                if (selected && tree.branches.has(selected.code)) branch(selected.code, true);
                break;
            case 'ArrowLeft':
            case 'h':
                if (!selected || filtered || w.favoritesOnly) break;
                if (w.expandedSubjects.includes(selected.code)) branch(selected.code, false);
                else if (selected.path.length)
                    move(tree.entries.findIndex((row) => row.code === selected?.path.at(-1)));
                break;
            case 's':
                if (selected && canStar()) star(selected.code);
                break;
            case 'ArrowDown':
            case 'j':
                move(index + 1);
                break;
            case 'ArrowUp':
            case 'k':
                move(index - 1);
                break;
            case 'PageDown':
                page(1);
                break;
            case 'PageUp':
                page(-1);
                break;
            case 'Home':
                move(0);
                break;
            case 'End':
                move(tree.entries.length - 1);
                break;
            default:
                return false;
        }
        return true;
    }
</script>

<div class={['subject-list', { visible: active }]} onfocusin={() => (active = true)}>
    <div class="lists">
        <button aria-pressed={!w.favoritesOnly} onclick={() => showList(false)}>All</button>
        <button aria-pressed={w.favoritesOnly} onclick={() => showList(true)}>
            <Star size={12} fill="currentColor" /> Favorites
        </button>
    </div>
    <div class="heading"><Tag size={13} /> Subjects</div>
    <label class="subject-filter">
        <Search size={14} />
        <input
            aria-label="Filter subjects"
            placeholder="Filter"
            value={query}
            bind:this={filter}
            onfocus={startFilter}
            oninput={(event) => {
                draft = event.currentTarget.value;
                branches.scrollTop = 0;
            }}
            onkeydown={filterKey}
            onblur={() => {
                if (!editing) return;
                if (interactingWithResults) applyFilter(draft.trim());
                else {
                    editing = false;
                    tick().then(() => (branches.scrollTop = draftScroll));
                }
            }}
        />
    </label>
    <div
        class="branches"
        role="group"
        aria-label="Subject tree"
        bind:this={branches}
        onpointerdown={() => (interactingWithResults = true)}
        onpointerup={() => {
            // Touch browsers can blur the filter after pointerup, just before the synthetic click.
            if (editing && interactingWithResults) applyFilter(draft.trim());
            interactingWithResults = false;
        }}
        onpointercancel={() => (interactingWithResults = false)}
        onscroll={() => {
            if (!editing) w.subjectScroll = branches.scrollTop;
        }}
    >
        {#each tree.entries as row, position (row.code)}
            {const depth = $derived(w.favoritesOnly ? 0 : row.path.length)}
            {const expanded = $derived(
                filtered
                    ? (tree.entries[position + 1]?.path.includes(row.code) ?? false)
                    : w.expandedSubjects.includes(row.code)
            )}
            {const isStarred = $derived(w.following.includes(row.code))}
            {const hasBranch = $derived(
                !w.favoritesOnly && tree.branches.has(row.code) && (!filtered || expanded)
            )}
            {const field = $derived(!row.path.length)}
            <div
                class={[
                    'subject',
                    {
                        continued: tree.entries
                            .slice(position + 1)
                            .some(
                                (next) => next.path.length === depth && next.path.at(-1) === row.path.at(-1)
                            ),
                        cursor: row === selected,
                        field,
                        chosen: w.subject === row.code
                    }
                ]}
                data-subject={row.code}
                style:padding-left={depth * 2 + 'ch'}
                onfocusin={(event) => {
                    if (!(event.target instanceof Element && event.target.closest('.star')))
                        w.subjectCursor = row.code;
                }}
            >
                {#if depth > 1}
                    {#each row.path.slice(1) as ancestor, level}
                        {#if tree.entries
                            .slice(position + 1)
                            .some((next) => next.path[level] === row.path[level] && next.path[level + 1] !== ancestor)}
                            <span class="stem" style:left={level * 2 + 0.5 + 'ch'} aria-hidden="true"></span>
                        {/if}
                    {/each}
                {/if}
                {#if depth}
                    <span class="connector" aria-hidden="true">
                        {tree.entries[position + 1]?.path[depth - 1] === row.path[depth - 1] ? '├─' : '└─'}
                    </span>
                {/if}
                {#if hasBranch}
                    <button
                        class="branch"
                        aria-expanded={expanded}
                        aria-label={(expanded ? 'Collapse ' : 'Expand ') + row.name}
                        disabled={filtered}
                        onclick={() => branch(row.code, !expanded)}
                    >
                        {expanded ? '▾' : '▸'}
                    </button>
                {:else if !w.favoritesOnly}
                    <span class="branch"></span>
                {/if}
                <button
                    class="star"
                    aria-label={(isStarred ? 'Unfollow ' : 'Follow ') + row.name}
                    aria-pressed={isStarred}
                    disabled={!available(row, w.provider)}
                    onclick={() => star(row.code)}
                >
                    <Star size={12} fill={isStarred ? 'currentColor' : 'none'} />
                </button>
                <button
                    class="subject-name"
                    aria-pressed={w.subject === row.code}
                    title={row.name}
                    onclick={(event) => {
                        w.subjectCursor = row.code;
                        select(event.detail === 0);
                    }}
                >
                    {#if !field}<span class="accent">{row.code}</span>{/if}
                    <span class="name">{row.name}</span>
                </button>
            </div>
        {:else}
            <p class="muted">
                {w.favoritesOnly && !w.following.length ? 'No favorites yet' : 'No matching subjects.'}
            </p>
        {/each}
    </div>
</div>

<style>
    .subject-list {
        width: clamp(32ch, 31%, 41ch);
        flex: none;
        display: flex;
        flex-direction: column;
        min-height: 0;
        border-right: 1px solid var(--line);
        padding-right: 0.65ch;
    }
    .lists,
    .heading,
    .subject-filter,
    .lists button {
        display: flex;
        align-items: center;
        gap: 0.6ch;
        flex: none;
    }
    .lists {
        height: 2em;
        color: var(--meta);
    }
    .lists button {
        padding: 0 1ch;
        min-height: 1.5em;
    }
    .lists [aria-pressed='true'] {
        color: var(--text);
        background: #354c66;
        font-weight: bold;
    }
    .heading {
        height: 2em;
        margin: 0.65em 0 1.2em;
        font-weight: 700;
    }
    .subject-filter {
        min-height: 42px;
        color: var(--meta);
        padding: 2px 1ch;
        margin: 0 0.4ch 1.7em;
        border: 1px solid var(--muted-terminal);
    }
    .subject-filter:focus-within {
        border-color: var(--cyan);
    }
    input {
        width: 100%;
        min-height: 30px;
        color: var(--text);
    }
    .branches {
        overflow-y: auto;
        min-height: 0;
        scrollbar-gutter: stable;
        overscroll-behavior: contain;
    }
    .subject {
        position: relative;
        display: flex;
        align-items: stretch;
        line-height: 1.4;
        min-height: max(24px, 1.4em);
    }
    .cursor {
        background: var(--select);
    }
    .subject.chosen .name {
        color: var(--cyan);
    }
    .subject.continued:not(.field)::after {
        position: absolute;
        top: 1.2em;
        bottom: 0;
        margin-left: -1.5ch;
        content: '';
        border-left: 1px solid var(--meta);
        pointer-events: none;
    }
    .subject:last-child::after {
        display: none;
    }
    .stem {
        position: absolute;
        inset-block: 0;
        border-left: 1px solid var(--meta);
        pointer-events: none;
    }
    .connector {
        position: absolute;
        margin-left: -2ch;
        color: var(--meta);
    }
    .branch,
    .star {
        display: flex;
        align-items: flex-start;
        justify-content: center;
        flex: none;
        line-height: inherit;
    }
    .branch {
        width: max(24px, 1.5ch);
    }
    .star {
        width: max(24px, 2.5ch);
        color: var(--meta);
        padding-top: 0.24em;
    }
    .star[aria-pressed='true'] {
        color: #f9bc60;
    }
    .subject-name {
        flex: 1;
        display: flex;
        line-height: inherit;
        text-align: left;
        min-width: 0;
        gap: 1ch;
    }
    .field .subject-name,
    .accent {
        font-weight: 700;
    }
    .accent {
        flex: 0 0 8ch;
        overflow-wrap: anywhere;
    }
    .name {
        overflow-wrap: anywhere;
        display: -webkit-box;
        -webkit-box-orient: vertical;
        -webkit-line-clamp: 3;
        line-clamp: 3;
        overflow: hidden;
    }
    @container (max-width: 720px) {
        .subject-list {
            display: none;
        }
        .subject-list.visible {
            display: flex;
            width: 100%;
            border: 0;
            padding: 0;
        }
        .accent {
            flex-basis: 8ch;
            overflow-wrap: normal;
        }
        .branch {
            width: 24px;
        }
        .star {
            width: 24px;
        }
        .heading {
            margin-top: 0;
        }
        .lists {
            order: 1;
            margin-bottom: 0.7em;
        }
        .branches {
            order: 2;
        }
        .subject-filter {
            margin-bottom: 1em;
        }
    }
    @media (pointer: coarse) {
        .subject {
            min-height: 34px;
        }
        .branch,
        .star {
            width: 30px;
            padding-top: 6px;
        }
        .star :global(svg) {
            width: 15px;
            height: 15px;
        }
        .subject-name {
            padding-block: 6px;
        }
        .lists button {
            min-height: 32px;
        }
        input {
            font-size: 16px;
        }
    }
</style>
