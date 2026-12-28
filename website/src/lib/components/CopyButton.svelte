<script lang="ts">
    import { Check, Copy, X } from '@lucide/svelte';
    import { onDestroy } from 'svelte';
    import { useSession } from '../playground/workspace.svelte';

    const session = useSession();

    let {
        value,
        label = 'Copy command',
        showLabel = false
    }: {
        value: string;
        label?: string;
        showLabel?: boolean;
    } = $props();
    let feedback = $state('');
    let timeout: ReturnType<typeof setTimeout>;

    async function copy() {
        clearTimeout(timeout);

        try {
            await navigator.clipboard.writeText(value);
            feedback = 'Copied';
        } catch {
            feedback = 'Copy unavailable. Select the text.';
        }

        timeout = setTimeout(() => {
            feedback = '';
        }, 2500);
    }

    onDestroy(() => clearTimeout(timeout));
</script>

<button disabled={!session.ready} class="copy" type="button" aria-label={label} title={label} onclick={copy}>
    {#if showLabel}
        <kbd>Enter</kbd> {label}
    {:else if feedback === 'Copied'}
        <Check size={17} />
    {:else if feedback}
        <X size={17} />
    {:else}
        <Copy size={16} />
    {/if}
    <span role="status">{feedback}</span>
</button>

<style>
    .copy {
        position: relative;
        display: inline-grid;
        flex: none;
        place-items: center;
        width: 42px;
        height: 42px;
        color: inherit;
    }

    .copy:has(kbd) {
        display: inline-flex;
        gap: 0.65em;
        width: auto;
        height: auto;
        min-height: 28px;
        color: var(--lime);
    }

    .copy:hover {
        color: var(--accent);
        background-color: var(--tint);
    }

    span:not(:empty) {
        position: absolute;
        z-index: 3;
        right: 0;
        bottom: calc(100% + 6px);
        width: max-content;
        max-width: 200px;
        padding: 6px 12px;
        border-radius: 5px;
        color: var(--paper);
        background: var(--ink);
        font: 500 15px/1.35 var(--body);
        white-space: normal;
    }
</style>
