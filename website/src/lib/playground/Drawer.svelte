<script lang="ts">
    import { ChevronDown, ChevronRight, X } from '@lucide/svelte';
    import { tick, untrack } from 'svelte';
    import { inks } from './highlights';
    import { currentRow, highlights, outline, visibleSections, type Row } from './outline';
    import { useWorkspace, type DrawerTab } from './workspace.svelte';

    let { scroll, close }: { scroll: HTMLElement; close: () => void } = $props();
    const w = useWorkspace();
    const reading = w.reading;
    const sections = outline(w.paper.sections);
    const annotations = $derived(reading.drawer === 'Annotations');
    const filtering = $derived(!annotations && !!reading.filter.trim());
    const rows = $derived(
        annotations
            ? highlights(reading.annotations)
            : visibleSections(sections, reading.folded, reading.filter)
    );
    const active = $derived(currentRow(rows, reading.page, reading.offset));
    let panel: HTMLElement;
    let filter = $state<HTMLInputElement>();
    let list: HTMLDivElement;

    function reveal(button: HTMLElement) {
        const bounds = list.getBoundingClientRect();
        const row = button.getBoundingClientRect();
        if (row.top < bounds.top) {
            list.scrollTop += row.top - bounds.top;
        } else if (row.bottom > bounds.bottom) {
            list.scrollTop += row.bottom - bounds.bottom;
        }
    }

    function focusRow(index: number, center = false) {
        const button = list.querySelector<HTMLButtonElement>('[data-jump="' + index + '"]');
        if (button) {
            button.focus({ preventScroll: true });
            if (center) {
                const bounds = list.getBoundingClientRect();
                list.scrollTop += button.getBoundingClientRect().top - bounds.top - bounds.height / 2;
            } else {
                reveal(button);
            }
        } else {
            panel.querySelector<HTMLButtonElement>('[aria-pressed="true"]')?.focus({ preventScroll: true });
        }
    }

    export function focusCurrent() {
        focusRow(active ? rows.indexOf(active) : 0, true);
    }

    async function select(tab: DrawerTab) {
        reading.drawer = tab;
        await tick();
        focusCurrent();
    }

    // Jumps from Notes and Chat must uncover the article just like outline clicks do.
    let previousJump = untrack(() => w.jump);
    $effect(() => {
        if (w.jump === previousJump) {
            return;
        }

        previousJump = w.jump;
        if (panel.getBoundingClientRect().right > scroll.getBoundingClientRect().left + 1) {
            close();
        }
    });

    function jump(index: number) {
        const row = rows[index];
        if (!row) {
            return;
        }

        focusRow(index);
        w.goTo(row, false);
    }

    function expanded(row: Row) {
        return !!row.number && !reading.folded.includes(row.number);
    }

    async function fold(index: number) {
        const number = rows[index].number;
        if (!number) {
            return;
        }

        reading.folded = reading.folded.includes(number)
            ? reading.folded.filter((id) => id !== number)
            : [...reading.folded, number];
        await tick();
        focusRow(index);
    }

    function moveBranch(index: number, right: boolean) {
        const row = rows[index];
        if (!row || filtering || !row.number) {
            return;
        }

        const expanded = row.expandable && !reading.folded.includes(row.number);
        if (row.expandable && right !== expanded) {
            fold(index);
        } else if (right && expanded) {
            focusRow(index + 1);
        } else if (!right && row.parent) {
            focusRow(rows.findIndex((entry) => entry.number === row.parent));
        }
    }

    async function filterKey(event: KeyboardEvent) {
        if (event.isComposing) {
            return;
        }
        if (event.key === 'Escape') {
            event.preventDefault();
            reading.filter = '';
            await tick();
            focusCurrent();
        } else if (event.key === 'Enter') {
            event.preventDefault();
            jump(active ? rows.indexOf(active) : 0);
        } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault();
            focusRow(event.key === 'ArrowDown' ? 0 : rows.length - 1);
        }
    }

    export function key(key: string) {
        const target = document.activeElement;
        if (!(target instanceof HTMLElement) || !panel.contains(target)) {
            return false;
        }
        if (key === '/' && filter) {
            filter.focus({ preventScroll: true });
            return true;
        }

        const index = Number(target.closest<HTMLElement>('[data-row]')?.dataset.row ?? -1);
        switch (key) {
            case 'ArrowDown':
            case 'j':
                focusRow(Math.min(rows.length - 1, index + 1));
                break;
            case 'ArrowUp':
            case 'k':
                focusRow(Math.max(0, index - 1));
                break;
            case 'Home':
                focusRow(0);
                break;
            case 'End':
                focusRow(rows.length - 1);
                break;
            case 'h':
            case 'l':
            case 'ArrowLeft':
            case 'ArrowRight':
                if (annotations) {
                    return false;
                }
                moveBranch(index, key === 'l' || key === 'ArrowRight');
                break;
            default:
                return false;
        }
        return true;
    }
</script>

<aside class="drawer" aria-label="Paper navigation" bind:this={panel}>
    <div class="filter">
        {#if annotations}
            <span class="muted">Marked passages</span>
        {:else}
            <span class="accent">/</span>
            <input
                bind:this={filter}
                bind:value={reading.filter}
                maxlength="128"
                aria-label="Filter sections"
                placeholder="Filter sections"
                onkeydown={filterKey}
                oninput={() => (list.scrollTop = 0)}
            />
        {/if}
        <button aria-label="Close paper navigation" title="Close" onclick={close}><X size={14} /></button>
    </div>
    <div class="content">
        <div class="tabs">
            <button aria-pressed={!annotations} onclick={() => select('Sections')}>Sections</button>
            <button aria-pressed={annotations} onclick={() => select('Annotations')}>Annotations</button>
        </div>
        <div class="heading"><span>{annotations ? 'EXCERPT' : 'PAPER'}</span>Page</div>
        <div class="rows" bind:this={list}>
            {#each rows as row, index (row)}
                <div class={['row', { child: row.parent && !filtering }]} data-row={index}>
                    {#if row.expandable && !filtering}
                        <button
                            class="fold"
                            aria-label={(expanded(row) ? 'Collapse ' : 'Expand ') + row.title}
                            aria-expanded={expanded(row)}
                            onclick={() => fold(index)}
                        >
                            {#if expanded(row)}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if}
                        </button>
                    {/if}
                    <button
                        class={['jump', { branch: row.expandable && !filtering }]}
                        data-jump={index}
                        aria-current={active === row ? 'location' : undefined}
                        onclick={() => jump(index)}
                    >
                        {#if row.color}
                            <span
                                class={['mark', { underlined: row.underline }]}
                                style:background={inks[row.color]}
                            ></span>
                        {:else}
                            <span class="number" aria-hidden="true">{row.number}</span>
                        {/if}
                        <span class={['title', { quoted: annotations }]}>{row.title}</span>
                        <span class="page">{row.page}</span>
                    </button>
                </div>
            {:else}
                <p class="muted" role="status">{annotations ? 'No annotations' : 'No matching sections'}</p>
            {/each}
        </div>
    </div>
</aside>

<style>
    .drawer {
        position: absolute;
        inset: 0 auto 0 0;
        width: min(95%, 320px);
        z-index: 2;
        display: flex;
        flex-direction: column;
        background: black;
        border-right: 1px solid var(--line);
    }

    .content {
        display: flex;
        flex-direction: column;
        min-height: 0;
        container: outline / inline-size;
    }

    .filter,
    .tabs,
    .heading,
    .row,
    .jump {
        display: flex;
        align-items: center;
    }

    .filter {
        flex: none;
        gap: 5px;
        background: #1a1c24;
        padding-left: 6px;
        height: var(--toolbar-height);
        margin-bottom: 6px;
    }

    .filter input {
        flex: 1;
        min-width: 0;
        height: 100%;
        color: var(--text);
    }

    .filter button {
        margin-left: auto;
        height: 100%;
        width: 28px;
        display: grid;
        place-items: center;
        color: var(--cyan);
        background: var(--select);
    }

    .tabs {
        color: var(--meta);
    }

    .tabs button {
        padding: 3px 0.6em;
    }

    .tabs [aria-pressed='true'] {
        background: #374e69;
        font-weight: 600;
        color: white;
    }

    .heading {
        padding: 4px 10px;
        color: var(--meta);
        justify-content: space-between;
    }

    .rows {
        overflow: auto;
        overscroll-behavior: contain;
        scrollbar-width: thin;
    }

    .row {
        align-items: stretch;
        position: relative;
    }

    .row.child {
        padding-left: 1em;
    }

    .fold {
        min-width: 24px;
    }

    .jump {
        flex: 1;
        min-width: 0;
        min-height: 28px;
        padding: 4px 10px 4px 24px;
        text-align: left;
        gap: 0.6em;
        align-items: baseline;
    }

    .jump.branch {
        padding-left: 0;
    }

    .number,
    .page {
        color: var(--meta);
    }

    .mark {
        width: 0.7em;
        height: 0.7em;
        flex: none;
    }

    .mark.underlined {
        height: 2px;
    }

    .title {
        overflow-wrap: anywhere;
    }

    .quoted {
        display: -webkit-box;
        -webkit-box-orient: vertical;
        -webkit-line-clamp: 3;
        line-clamp: 3;
        overflow: hidden;
    }

    .page {
        margin-left: auto;
    }

    .row:has([aria-current]),
    .row:focus-within {
        background: var(--select);
        color: var(--cyan);
    }

    @media (hover: hover) {
        .row:hover:not(:focus-within, :has([aria-current])) {
            background: #353c4a;
        }

        .drawer .row :is(.jump, .fold):enabled:hover {
            background: transparent;
        }

        .drawer .tabs [aria-pressed='true']:enabled:hover {
            background: #374e69;
            color: var(--cyan);
        }
    }

    @media (hover: hover) and (prefers-reduced-motion: no-preference) {
        .row,
        .tabs button,
        .filter button {
            transition: background-color 120ms ease-out;
        }
    }

    .rows p {
        padding: 6px;
        text-align: center;
    }

    @media (min-width: 1101px) {
        :global(.terminal:not(.no-tree)) .drawer {
            left: calc(0px - var(--extension));
            width: calc(var(--extension) + var(--rail));
        }

        :global(.terminal:not(.no-tree)) .filter {
            position: absolute;
            bottom: calc(100% + var(--gap));
            left: 0;
            width: var(--extension);
            margin-bottom: 0;
        }
    }

    @container pdf (max-width: 420px) {
        .drawer {
            width: 100%;
        }
    }

    @container outline (max-width: 230px) {
        .tabs button {
            font-size: 0.87em;
            padding-inline: 0.25em;
        }

        .row.child {
            padding-left: 0.5em;
        }
    }

    @media (pointer: coarse) {
        .jump,
        .tabs button {
            min-height: 40px;
        }

        .filter input {
            font-size: 16px;
        }

        .fold,
        .filter button {
            min-width: 36px;
        }
    }

    @media (prefers-reduced-motion: no-preference) {
        .content {
            animation: reveal 145ms ease-out;
        }
        @keyframes reveal {
            from {
                clip-path: inset(0 100% 0 0);
            }
            to {
                clip-path: inset(0);
            }
        }
    }
</style>
