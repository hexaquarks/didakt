<script lang="ts">
    import { Search, X } from '@lucide/svelte';
    import Guide from '../../lib/components/Guide.svelte';
    import { useSession } from '../../lib/playground/workspace.svelte';
    import { shortcuts } from '../../lib/shortcuts';

    const session = useSession();
    let search = $state('');
    let input: HTMLInputElement;

    function normalize(value: string) {
        return value
            .toLowerCase()
            .replaceAll('ctrl+', 'ctrl-')
            .replaceAll('ctrl-x', 'prefix')
            .replaceAll('’', "'");
    }

    const terms = $derived(normalize(search.trim()).split(/\s+/));
    const matches = $derived(
        shortcuts
            .map((section) => {
                const groups = section.groups
                    .map((group) => {
                        const bindings = group.bindings.filter(([keys, action]) => {
                            const text = normalize([section.title, group.name, keys, action].join(' '));
                            return terms.every((term) => text.includes(term));
                        });

                        return { name: group.name, bindings };
                    })
                    .filter((group) => group.bindings.length > 0);

                return { ...section, groups };
            })
            .filter((section) => section.groups.length > 0)
    );
    const count = $derived(
        matches.flatMap((section) => section.groups.flatMap((group) => group.bindings)).length
    );

    function clear() {
        search = '';
        input.focus();
    }
</script>

<svelte:head>
    <title>Keyboard shortcuts — Didakt</title>
    <meta
        name="description"
        content="Search Didakt keyboard shortcuts for the PDF reader, discovery, citations, the reading queue, projects, notes and AI Chat."
    />
</svelte:head>

<Guide
    chapters={matches}
    title="Keyboard shortcuts"
    summary="Didakt supports both keyboard and mouse navigation across its main workflows. The playground supports a subset of the terminal shortcuts."
>
    <div class="search">
        <label>
            <Search size={21} />
            <input
                type="search"
                disabled={!session.ready}
                bind:this={input}
                bind:value={search}
                placeholder="Search keys, actions or panes"
                aria-label="Search shortcuts"
            />
            {#if search}
                <button aria-label="Clear search" onclick={clear}><X size={21} /></button>
            {/if}
        </label>
        <div class="meta">
            <span>The default <kbd>prefix</kbd> is <kbd>Ctrl+x</kbd>. Press it before the next key.</span>
            <span role="status">{count} {count === 1 ? 'shortcut' : 'shortcuts'}</span>
        </div>
    </div>

    {#each matches as section (section.id)}
        <section id={section.id}>
            <h2>{section.title}</h2>
            {#each section.groups as group (group.name)}
                <h3>{group.name}</h3>
                <dl>
                    {#each group.bindings as [keys, action]}
                        <div class="binding">
                            <dt><kbd>{keys}</kbd></dt>
                            <dd>{action}</dd>
                        </div>
                    {/each}
                </dl>
            {/each}
        </section>
    {:else}
        <div class="empty">
            <h2>No shortcuts found</h2>
            <button class="text-link" onclick={clear}>Show all shortcuts</button>
        </div>
    {/each}
</Guide>

<style>
    .search {
        position: sticky;
        z-index: 1;
        top: 0;
        padding: 12px 0 22px;
        background: var(--paper);
    }

    label {
        display: flex;
        align-items: center;
        gap: 14px;
        padding: 0 16px;
        border: 1px solid #71778b;
        border-radius: 8px;
        background: var(--page);
        color: var(--muted);
    }

    label:focus-within {
        outline: 2px solid var(--accent);
        outline-offset: 1px;
    }

    input {
        flex: 1;
        height: 54px;
        outline: none;
        color: var(--ink);
    }

    input::placeholder {
        color: var(--muted);
    }

    input::-webkit-search-cancel-button {
        appearance: none;
    }

    label button {
        display: grid;
        place-items: center;
        width: 42px;
        height: 42px;
        margin-right: -8px;
    }

    .meta {
        display: flex;
        justify-content: space-between;
        gap: 12px;
        margin-top: 12px;
        font-size: 16px;
        color: var(--secondary);
    }

    [role='status'] {
        flex: none;
        font-variant-numeric: tabular-nums;
    }

    .search ~ section {
        scroll-margin-top: 125px;
    }

    .binding {
        display: grid;
        grid-template-columns: 35% 1fr;
        align-items: baseline;
        gap: 12px;
        padding: 10px 0;
        font-size: 18px;
        line-height: 1.35;
        border-bottom: 1px solid var(--rule);
    }

    .binding:last-child {
        border: none;
    }

    .binding kbd {
        padding: 4px 8px;
        line-height: 1.5;
    }

    .empty {
        padding: 2em 0;
    }

    @media (max-width: 660px) {
        .search {
            padding-bottom: 13px;
        }

        .search ~ section {
            scroll-margin-top: 145px;
        }

        .meta {
            font-size: 15px;
        }

        input {
            font-size: 17px;
            height: 48px;
        }

        .binding {
            grid-template-columns: 37% 1fr;
            font-size: 17px;
        }

        .binding kbd {
            padding: 2px 4px;
        }
    }

    @media (max-height: 520px) {
        .search {
            position: static;
        }

        .search ~ section {
            scroll-margin-top: 0;
        }
    }
</style>
