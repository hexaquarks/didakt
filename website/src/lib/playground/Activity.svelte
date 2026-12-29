<script lang="ts">
    import { History, Eye, Bookmark, FilePenLine, CirclePlus } from '@lucide/svelte';
    import { onMount, tick } from 'svelte';
    import { useWorkspace } from './workspace.svelte';
    const w = useWorkspace();
    let list = $state<HTMLDivElement>()!;
    const current = $derived(w.history[w.activityCursor]);
    let unavailable = $state(false);
    let editing = $state('');
    let editor = $state<HTMLTextAreaElement>();
    let initial = '';
    function finishEdit() {
        const id = editing;
        if (!id) return;
        editing = '';
        if (w.readings[id].note !== initial) {
            w.noteEdited[id] = Date.now();
            w.record('Edited note — ' + current.title, id);
            w.activityCursor++;
        }
        select(w.activityCursor);
    }
    const canOpen = $derived(
        current && !current.action.startsWith('Removed') && (current.paperId || current.subject)
    );
    function reveal() {
        list?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' });
    }
    onMount(reveal);
    function select(index: number) {
        unavailable = false;
        w.activityCursor = index;
        w.focus('main');
        tick().then(reveal);
    }
    export function hasActiveFilter() {
        return !!editing;
    }
    export function key(key: string) {
        if (editing) {
            if (key === 'Escape') finishEdit();
            return key === 'Escape';
        }
        const last = w.history.length - 1;
        switch (key) {
            case 'ArrowDown':
            case 'j':
                select(Math.min(last, w.activityCursor + 1));
                break;
            case 'ArrowUp':
            case 'k':
                select(Math.max(0, w.activityCursor - 1));
                break;
            case 'PageDown':
            case 'PageUp': {
                const stride = Math.floor(
                    list.clientHeight / (list.querySelector('button')?.offsetHeight || 24)
                );
                select(
                    Math.min(last, Math.max(0, w.activityCursor + (key === 'PageDown' ? stride : -stride)))
                );
                break;
            }
            case 'Home':
                select(0);
                break;
            case 'End':
                select(last);
                break;
            case 'Enter':
                if (!canOpen) break;
                if (current.paperId) {
                    const entry = current;
                    const id = entry.paperId!;
                    const newer = w.history.slice(0, w.activityCursor);
                    const removed = newer.some(
                        (event) => event.paperId === id && event.action === 'Removed from saved papers'
                    );

                    if (!w.saved.includes(id) && removed) {
                        unavailable = true;
                        break;
                    }
                    if (entry.action === 'Edited note') {
                        editing = id;
                        initial = w.readings[id].note;
                        tick().then(() => editor?.focus());
                        break;
                    }
                    w.openPaper(id);
                    w.activityCursor = Math.max(0, w.history.indexOf(entry));
                } else if (current.subject) w.showCollection('Browse', current.subject);
                break;
            case 'Escape':
                w.focus('tree');
                break;
            default:
                return false;
        }
        return true;
    }
</script>

<div class="shelf">
    {#if editing}
        <div class="shelf-title">{current.title}</div>
        <textarea
            bind:this={editor}
            aria-label="Paper notes"
            bind:value={w.readings[editing].note}
            onkeydown={(e) => {
                if (e.key === 'Escape') {
                    e.preventDefault();
                    finishEdit();
                }
            }}></textarea>
        <div class="pane-footer"><button onclick={finishEdit}><kbd>Esc</kbd> Back</button></div>
    {:else}
        <div class="shelf-title">
            <History size={15} /> Activity {#if !unavailable}<span class="muted">
                    UTC
                </span>{/if}{#if unavailable}<span role="status" style="color:#f9be55">
                    Target unavailable
                </span>{/if}
        </div>
        <div class="rows" bind:this={list}>
            {#each w.history as event, index}
                {const Icon = $derived(
                    event.action === 'Opened'
                        ? Eye
                        : event.action === 'Saved'
                          ? Bookmark
                          : event.action === 'Edited note'
                            ? FilePenLine
                            : CirclePlus
                )}
                <button
                    aria-current={index === w.activityCursor ? 'true' : undefined}
                    onclick={() => select(index)}
                    onkeydown={(e) => {
                        if (e.key === 'Enter') {
                            e.preventDefault();
                            w.activityCursor = index;
                            key('Enter');
                        }
                    }}
                >
                    <Icon size={14} class="accent" /><span class="muted">{event.action}</span><span>
                        {event.title}
                    </span>
                    <time class="muted"><span>{event.time.slice(0, 5)}</span>{event.time.slice(5)}</time>
                </button>
            {/each}
        </div>
        <div class="pane-footer">
            {#if canOpen}<button onclick={() => key('Enter')}>
                    <kbd>Enter</kbd> <strong>Open</strong>
                </button>{/if}
        </div>
    {/if}
</div>

<style>
    textarea {
        flex: 1;
        min-height: 0;
        resize: none;
        background: black;
        border: 0;
        color: inherit;
        font: inherit;
    }
    .rows {
        overflow: auto;
        flex: 1;
        padding-top: 1em;
        border-top: 1px solid var(--line);
    }
    .rows button {
        display: grid;
        grid-template-columns: 2ch 14ch minmax(0, 1fr) auto;
        align-items: center;
        text-align: left;
        width: 100%;
        gap: 1ch;
        min-height: 24px;
        padding: 0 0.7ch;
    }
    .rows button[aria-current] {
        background: var(--select);
    }
    .rows span {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
    }
    @container (max-width:650px) {
        .rows button {
            grid-template-columns: 2ch 8ch minmax(0, 1fr) auto;
            min-height: 38px;
            gap: 0.5ch;
        }
        time span {
            display: none;
        }
    }
</style>
