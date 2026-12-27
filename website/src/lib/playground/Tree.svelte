<script lang="ts">
    import {
        Bell,
        Bookmark,
        ChevronDown,
        ChevronRight,
        Eye,
        Folder,
        History,
        List,
        Search,
        SquarePen
    } from '@lucide/svelte';
    import { subjects } from './catalog';
    import { useWorkspace, type Collection } from './workspace.svelte';

    const w = useWorkspace();
    let expanded = $state(true);
    let tree: HTMLElement;

    function openProject(index: number) {
        w.projectIndex = index;
        w.showCollection('Project');
    }

    function isActive(collection: Collection) {
        return w.collection === collection ? 'true' : undefined;
    }

    export function key(key: string) {
        const items = Array.from(tree.querySelectorAll('button'));
        const index = items.findIndex((button) => button === document.activeElement);

        switch (key) {
            case 'h':
            case 'ArrowLeft':
            case 'l':
            case 'ArrowRight':
                expanded = key === 'l' || key === 'ArrowRight';
                tree.querySelector<HTMLButtonElement>('[aria-expanded]')?.focus();
                break;
            case 'ArrowUp':
            case 'k':
                items[Math.max(index - 1, 0)]?.focus();
                break;
            case 'ArrowDown':
            case 'j':
                items[Math.min(index + 1, items.length - 1)]?.focus();
                break;
            case 'Escape':
                w.focus('main');
                break;
            default:
                return false;
        }

        return true;
    }
</script>

<nav aria-label="Library tree" bind:this={tree}>
    <div class="logo">didakt</div>
    <p>Library</p>
    <button aria-current={isActive('Saved papers')} onclick={() => w.showCollection('Saved papers')}>
        <Bookmark size={14} fill="currentColor" />
        <span>Saved papers<small>{w.saved.length} {w.saved.length === 1 ? 'paper' : 'papers'}</small></span>
    </button>
    <button aria-current={isActive('Reading queue')} onclick={() => w.showCollection('Reading queue')}>
        <List size={15} />
        <span>Reading queue<small>{w.queue.length} to read</small></span>
    </button>
    <button aria-current={isActive('All notes')} onclick={() => w.showCollection('All notes')}>
        <SquarePen size={15} /> All notes
    </button>

    <p>Discover</p>
    <button class="browse" aria-current={isActive('Browse')} onclick={() => w.showCollection('Browse')}>
        <Search size={15} /> Browse
    </button>
    <button aria-current={isActive('What’s new')} onclick={() => w.showCollection('What’s new')}>
        <Bell size={14} fill="currentColor" />
        <span>What’s new<small class="attention">{w.unread.length} unread</small></span>
    </button>
    <button aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
        <Eye size={15} />
        <span>
            Following<small>{w.following.length} {w.following.length === 1 ? 'subject' : 'subjects'}</small>
        </span>
        {#if expanded}<ChevronDown size={12} />{:else}<ChevronRight size={12} />{/if}
    </button>
    {#if expanded}
        <div class="branches">
            {#each w.following as subject}
                <button title={subjects[subject]} onclick={() => w.showCollection('Browse', subject)}>
                    <span>
                        <span class="name">{subjects[subject]}</span><small class="accent">{subject}</small>
                    </span>
                </button>
            {/each}
        </div>
    {/if}

    <p>Projects</p>
    <button aria-current={isActive('Manage projects')} onclick={() => w.showCollection('Manage projects')}>
        <Folder size={15} fill="currentColor" />
        <span>
            Manage projects<small>
                {w.projects.length}
                {w.projects.length === 1 ? 'project' : 'projects'}
            </small>
        </span>
    </button>
    <div class="branches">
        {#each w.projects as project, index}
            <button
                aria-current={w.collection === 'Project' && w.projectIndex === index ? 'true' : undefined}
                title={project.name}
                onclick={() => openProject(index)}
            >
                <span>
                    <span class="name">{project.name}</span><small>
                        {project.ids.length}
                        {project.ids.length === 1 ? 'paper' : 'papers'}
                    </small>
                </span>
            </button>
        {/each}
    </div>
    <button class="activity" aria-current={isActive('Activity')} onclick={() => w.showCollection('Activity')}>
        <History size={15} /> Activity
    </button>
</nav>

<style>
    nav {
        position: relative;
        overflow: auto;
        height: 100%;
        scrollbar-width: thin;
    }

    .logo,
    p {
        padding-inline: 0.7em;
        font-weight: 600;
    }

    .logo {
        color: var(--cyan);
        margin-bottom: 1.3em;
    }

    p {
        color: var(--muted-terminal);
        text-transform: uppercase;
        margin: 2em 0 1.15em;
    }

    p:first-of-type {
        margin-top: 0;
    }

    button {
        display: flex;
        min-height: 26px;
        width: 100%;
        align-items: flex-start;
        text-align: left;
        gap: 0.85em;
        padding: 0.14em 0.4em 0.14em 0.65em;
        border-left: 1px solid transparent;
    }

    button[aria-current] {
        background: var(--select);
        border-color: var(--cyan);
    }

    button :global(svg) {
        color: var(--cyan);
        height: 1.32em;
        stroke-width: 2.1;
    }

    [aria-expanded] :global(svg:last-child) {
        color: var(--text);
    }

    span {
        flex: 1;
        min-width: 0;
    }

    small,
    .name {
        display: block;
        font-size: inherit;
        overflow: hidden;
        white-space: nowrap;
        text-overflow: ellipsis;
    }

    small {
        color: var(--meta);
    }

    .attention {
        color: #f9bc60;
    }

    .browse {
        margin-bottom: 1em;
    }

    .branches {
        padding-left: calc(1.6em + 15px);
    }

    .branches button {
        position: relative;
        padding-left: 1.7em;
        padding-right: 0;
    }

    .branches button::before,
    .branches button::after {
        position: absolute;
        left: 0.3em;
        content: '';
        background: var(--muted-terminal);
    }

    .branches button::before {
        top: 0;
        width: 1px;
        height: 100%;
    }

    .branches button:last-child::before {
        height: 0.8em;
    }

    .branches button::after {
        top: 0.8em;
        width: 0.9em;
        height: 1px;
    }

    .activity {
        margin-top: 2.3em;
    }

    @media (max-width: 800px), (max-width: 1100px) and (max-height: 540px) {
        nav {
            padding: 12px;
        }

        button {
            min-height: 42px;
            padding-block: 7px;
        }

        .logo {
            display: none;
        }

        p {
            margin-block: 1.5em 0.5em;
        }

        .browse {
            margin-bottom: 0;
        }
    }
</style>
