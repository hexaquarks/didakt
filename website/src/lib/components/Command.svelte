<script lang="ts">
    import CopyButton from './CopyButton.svelte';

    let { command, appearance }: { command: string; appearance?: 'terminal' } = $props();
</script>

<div class={['command', { terminal: appearance === 'terminal' }]}>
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

    .terminal {
        display: grid;
        grid-template-columns: auto minmax(0, 1fr) auto;
        gap: 0 0.7rem;
        padding: 0;
        border-radius: 8px;
    }

    .terminal::before {
        content: '';
        grid-column: 1 / -1;
        height: 24px;
        border-bottom: 1px solid var(--rule);
        border-radius: 7px 7px 0 0;
        background:
            radial-gradient(circle at 15px center, var(--rule) 3px, transparent 3.5px),
            radial-gradient(circle at 25px center, var(--rule) 3px, transparent 3.5px),
            radial-gradient(circle at 35px center, var(--rule) 3px, transparent 3.5px), #101315;
    }

    .terminal span,
    .terminal code {
        align-self: start;
        padding-top: 14px;
    }

    .terminal span {
        margin-left: 14px;
    }

    .terminal :global(button.copy) {
        margin: 4px;
        border: 1px solid var(--rule);
        border-radius: 5px;
    }

    .terminal :global(button.copy:focus-visible) {
        outline-offset: -3px;
    }

    @media (max-width: 480px) {
        .command {
            gap: 6px;
            padding-left: 10px;
            font-size: clamp(11px, 3vw, 13px);
        }
    }
</style>
