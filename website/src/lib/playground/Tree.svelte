<script lang="ts">
    import wordmark from '../../../../docs/assets/didakt-dark.svg?no-inline';
    import { Bell, Bookmark, Eye, Folder, History, List, Search, SquarePen } from '@lucide/svelte';
    import { subjects } from './catalog';
    import { useWorkspace, type Collection } from './workspace.svelte';

    const w = useWorkspace();
    let followingExpanded = $state(true);
    let projectsExpanded = $state(true);
    let tree: HTMLElement;
    let manager: HTMLButtonElement;

    function toggleProjects() {
        projectsExpanded = !projectsExpanded;
        manager.focus();
    }

    function openProject(index: number, section: 'Project' | 'Notebook' = 'Project') {
        w.projectIndex = index;
        w.showCollection(section);
    }

    function isActive(collection: Collection) {
        return w.collection === collection ? 'true' : undefined;
    }

    export function key(key: string) {
        const items = Array.from(tree.querySelectorAll<HTMLButtonElement>('button:not(.disclosure)'));
        const focused = document.activeElement;
        const selection = focused?.matches('.disclosure') ? focused.previousElementSibling : focused;
        const index = items.findIndex((button) => button === selection);

        switch (key) {
            case 'h':
            case 'ArrowLeft':
            case 'l':
            case 'ArrowRight': {
                const expand = key === 'l' || key === 'ArrowRight';
                const row = selection?.closest<HTMLElement>('.project');

                if (row) {
                    w.projects[Number(row.dataset.index)].expanded = expand;
                    row.querySelector('button')?.focus();
                } else if (selection === manager && w.activeProjects.length) {
                    projectsExpanded = expand;
                    manager.focus();
                } else if (
                    items[index]?.closest('.following') ||
                    items[index]?.hasAttribute('aria-expanded')
                ) {
                    followingExpanded = expand;
                    tree.querySelector<HTMLButtonElement>('[aria-expanded]')?.focus();
                }
                break;
            }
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
    <button class="logo" aria-label="About Didakt" onclick={() => (w.dialog = 'about')}>
        <img src={wordmark} alt="Didakt" />
    </button>
    <p>Library</p>
    <button aria-current={isActive('Saved papers')} onclick={() => w.showCollection('Saved papers')}>
        <Bookmark size={14} fill="currentColor" />
        <span>Saved papers<small>{w.saved.length} {w.saved.length === 1 ? 'paper' : 'papers'}</small></span>
    </button>
    <button aria-current={isActive('Reading queue')} onclick={() => w.showCollection('Reading queue')}>
        <List size={15} />
        <span>Reading queue<small>{w.upNext.length} to read</small></span>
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
        <span>
            What’s new
            {#if w.latestCount}
                <small class="attention">
                    {w.latestCount}
                    {w.latestCount === 1 ? 'paper' : 'papers'} today
                </small>
            {/if}
        </span>
    </button>
    <button aria-expanded={followingExpanded} onclick={() => (followingExpanded = !followingExpanded)}>
        <Eye size={15} />
        <span>
            Following<small>{w.following.length} {w.following.length === 1 ? 'subject' : 'subjects'}</small>
        </span>
        {followingExpanded ? '▾' : '▸'}
    </button>
    {#if followingExpanded}
        <div class="branches following">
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
    <div class="manager">
        <button
            bind:this={manager}
            aria-current={isActive('Manage projects')}
            onclick={() => w.showCollection('Manage projects')}
        >
            <Folder size={15} fill="currentColor" />
            <span>
                Manage projects<small>
                    {w.activeProjects.length}
                    {w.activeProjects.length === 1 ? 'project' : 'projects'}
                </small>
            </span>
        </button>
        {#if w.activeProjects.length}
            <button
                class="disclosure"
                aria-expanded={projectsExpanded}
                aria-label={projectsExpanded ? 'Collapse project list' : 'Expand project list'}
                onclick={toggleProjects}
            >
                {projectsExpanded ? '▾' : '▸'}
            </button>
        {/if}
    </div>
    <div class="branches">
        {#each projectsExpanded ? w.activeProjects : [] as project}
            {const index = $derived(w.projects.indexOf(project))}
            <div class="project" data-index={index}>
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
                <button
                    class="disclosure"
                    aria-expanded={!!project.expanded}
                    aria-label={project.expanded ? 'Collapse project' : 'Expand project'}
                    onclick={() => (project.expanded = !project.expanded)}
                >
                    {project.expanded ? '▾' : '▸'}
                </button>
                {#if project.expanded}
                    <div class="branches">
                        <button onclick={() => openProject(index)}>Papers</button>
                        <button
                            aria-current={w.collection === 'Notebook' && w.projectIndex === index
                                ? 'true'
                                : undefined}
                            onclick={() => openProject(index, 'Notebook')}
                        >
                            Notebook
                        </button>
                    </div>
                {/if}
            </div>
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
        padding-block: 0;
        margin-bottom: 1lh;
    }

    .logo img {
        width: min(100%, 10em);
        margin-top: -0.65em;
        height: auto;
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

    .manager,
    .project {
        position: relative;
    }
    .manager > button:first-child,
    .project > button:first-child {
        padding-right: 2em;
    }
    .manager .disclosure,
    .project .disclosure {
        position: absolute;
        right: 0;
        top: 0;
        width: max(26px, 2em);
        justify-content: center;
        padding-inline: 0;
    }
    .manager .disclosure {
        justify-content: flex-end;
        padding-right: 0.4em;
    }
    .project .disclosure::after,
    .project .disclosure::before {
        display: none;
    }
    button:focus-visible {
        box-shadow: inset 2px 0 var(--cyan);
        background: var(--select);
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

        .logo img {
            width: 7em;
        }

        p {
            margin-block: 1.5em 0.5em;
        }

        .browse {
            margin-bottom: 0;
        }
    }
</style>
