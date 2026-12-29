<script lang="ts">
    import CopyButton from './CopyButton.svelte';

    let { command }: { command: string } = $props();
</script>

<div class="command">
    <span aria-hidden="true">$</span>
    <code>
        {#each command.split(/(?<=\w\/)/) as segment, index}
            {#if index}<wbr />{/if}{segment}
        {/each}
    </code>
    <CopyButton value={command} />
</div>

<style>
    .command {
        display: flex;
        align-items: center;
        gap: 0.7rem;
        min-width: 0;
        padding: 3px 3px 3px 16px;
        border: 1px solid var(--rule);
        border-radius: 5px;
        background: var(--page);
        color: var(--ink);
        font: 500 14px/1.5 var(--mono);
    }

    .command:focus-within,
    .command:hover {
        border-color: var(--accent);
    }

    @media (prefers-reduced-motion: no-preference) {
        .command {
            transition: border-color 160ms ease;
        }
    }

    span {
        align-self: flex-start;
        padding-top: 10px;
        color: var(--accent);
        user-select: none;
    }

    code {
        flex: 1;
        padding: 10px 0;
        overflow-wrap: anywhere;
        user-select: all;
    }

    @media (max-width: 480px) {
        .command {
            gap: 6px;
            padding-left: 10px;
            font-size: clamp(11px, 3vw, 13px);
        }
    }
</style>
