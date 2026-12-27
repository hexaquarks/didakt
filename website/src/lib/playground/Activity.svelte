<script lang="ts">
    import { History, Eye, Bookmark, FilePenLine, CirclePlus } from '@lucide/svelte';
    import { onMount, tick } from 'svelte';
    import { useWorkspace } from './workspace.svelte';
    const w = useWorkspace();
    let list: HTMLDivElement;
    const current = $derived(w.history[w.activityCursor]);
    function reveal() {
        list.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest' });
    }
    onMount(reveal);
    function select(index: number) {
        w.activityCursor = index;
        w.focus('main');
        tick().then(reveal);
    }
    export function hasActiveFilter() {
        return false;
    }
    export function key(key: string) {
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
            case 'Home':
                select(0);
                break;
            case 'End':
                select(last);
                break;
            case 'Enter':
                if (current.paperId) {
                    const id = current.paperId;
                    w.activityCursor++;
                    w.openPaper(id);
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
    <div class="shelf-title"><History size={15} /> Activity <span class="muted">UTC</span></div>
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
        {#if current?.paperId || current?.subject}<button onclick={() => key('Enter')}>
                <kbd>Enter</kbd> <strong>Open</strong>
            </button>{/if}
    </div>
</div>

<style>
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
