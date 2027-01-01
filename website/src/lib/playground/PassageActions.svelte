<script lang="ts">
    import { inks, intersects, samePassage, selectedPassage, type Ink, type Passage } from './highlights';
    import { byline } from './papers';
    import { useWorkspace } from './workspace.svelte';

    let { scroll }: { scroll?: HTMLElement } = $props();
    const w = useWorkspace();
    const palette = Object.keys(inks) as Ink[];
    let passage = $state.raw<Passage>();
    let choosing = $state(false);
    let exact = $derived(passage && matchingMark(passage));
    let removable = $derived(exact ?? (passage && lastOverlap(passage)));

    function matchingMark(selected: Passage) {
        return w.reading.annotations.find((mark) => samePassage(mark, selected));
    }

    function lastOverlap(selected: Passage) {
        return w.reading.annotations.findLast((mark) => intersects(mark, selected));
    }

    export function hasSelection() {
        return Boolean(passage);
    }

    function selectionChanged() {
        passage = scroll && selectedPassage(scroll);
        choosing = false;
    }

    function clearSelection() {
        document.getSelection()?.removeAllRanges();
        passage = undefined;
        choosing = false;
        w.focus('main');
    }

    function apply(color?: Ink, underline = false) {
        if (!passage) {
            return;
        }

        // Recolor only an exact match. Removal may also target the last overlapping mark.
        const target = color ? exact : removable;
        const retained = w.reading.annotations.filter((mark) => mark !== target);

        if (color) {
            w.ink = color;
            retained.push({ ...passage, color, underline });
            w.record((underline ? 'Underlined' : 'Highlighted') + ' on p. ' + passage.fragments[0].page);
        } else {
            w.record('Annotation removed');
        }

        w.reading.annotations = retained;
        clearSelection();
    }

    function addNote() {
        if (!passage) {
            return;
        }

        const { text, fragments } = passage;
        clearSelection();
        w.appendNote(fragments[0].page, '“' + text + '”');
    }

    function quoteWithSource() {
        if (!passage) {
            return;
        }

        const { text, fragments } = passage;
        const first = fragments[0].page;
        const last = fragments[fragments.length - 1].page;
        const pages = first === last ? `p. ${first}` : `pp. ${first}–${last}`;
        const source = `${byline(w.paper)}, ${w.paper.pmcid || w.paper.id}, PDF ${pages}`;
        const separator = w.reading.note ? '\n\n' : '';

        clearSelection();
        w.appendNoteBlock(`${separator}> ${text}\n\n${source}\n`);
        w.noteAppendFocus = w.focusChange;
    }

    export function key(key: string) {
        if (!passage) {
            return false;
        }

        if (key === 'T' && !choosing) {
            quoteWithSource();
        } else if (key === 'h') {
            apply(w.ink);
        } else if (key === 'U') {
            apply(w.ink, true);
        } else if (key === 'c') {
            choosing = !choosing;
        } else if (choosing && palette[Number(key) - 1]) {
            apply(palette[Number(key) - 1]);
        } else if (key === 'u' && removable) {
            apply();
        } else if (key === 'Escape' && choosing) {
            choosing = false;
        } else if (key === 'Escape') {
            clearSelection();
        } else {
            return false;
        }

        return true;
    }

    // Keep the browser range intact until the chosen action runs.
    function keepSelection(event: MouseEvent) {
        event.preventDefault();
    }
</script>

<svelte:document onselectionchange={selectionChanged} />

{#if passage && choosing}
    {#each palette as color, index}
        <button
            onmousedown={keepSelection}
            onclick={() => apply(color)}
            aria-label={'Highlight in ' + color}
            title={color}
            style:color={inks[color]}
        >
            <kbd>{index + 1}</kbd> <span class="swatch"></span>
        </button>
    {/each}
    <button onmousedown={keepSelection} onclick={() => (choosing = false)}>Back</button>
{:else if passage}
    <button onmousedown={keepSelection} class="compact" onclick={() => apply(w.ink)}>
        <kbd>h</kbd> Highlight
    </button>
    <button
        onmousedown={keepSelection}
        class="compact"
        onclick={() => apply(w.ink, true)}
        aria-label="Underline"
    >
        <kbd>U</kbd> Underline
    </button>
    <button
        onmousedown={keepSelection}
        onclick={() => (choosing = true)}
        aria-label="Choose annotation color"
        title="Choose annotation color"
        style:color={inks[w.ink]}
    >
        <kbd>c</kbd> <span class="swatch"></span>
    </button>
    {#if removable}
        <button onmousedown={keepSelection} class="compact" onclick={() => apply()}>
            <kbd>u</kbd> Remove
        </button>
    {/if}
    <button onmousedown={keepSelection} onclick={addNote}>Add to notes</button>
    <button onmousedown={keepSelection} onclick={quoteWithSource}>Quote with source</button>
{:else}
    <button onclick={() => w.returnToCollection()}><kbd>Esc</kbd> Back</button>
    <button onclick={() => w.actionFor(w.activeId)}><kbd>a</kbd> Actions</button>
{/if}

<style>
    .swatch {
        background: currentColor;
        width: 14px;
        height: 14px;
        border-radius: 2px;
    }

    @container pdf (max-width: 380px) {
        button.compact kbd {
            display: none;
        }
    }
</style>
