<script lang="ts">
    import { ArrowDown, ArrowRight, ExternalLink, Maximize2, Minimize2, RotateCcw } from '@lucide/svelte';
    import { tick } from 'svelte';
    import Command from '../lib/components/Command.svelte';
    import { openingPaper } from '../lib/playground/papers';
    import Terminal from '../lib/playground/Terminal.svelte';
    import { useSession, Workspace } from '../lib/playground/workspace.svelte';
    import { brew, cargo, release, repository } from '../lib/site';

    const session = useSession();
    let workspace = $derived(session.current);
    let terminal = $state<Terminal>()!;
    let playground: HTMLElement;
    let install = $state('Homebrew');

    async function start(action?: 'browse' | 'citations' | 'notes' | 'figure') {
        if (action === 'browse') {
            workspace.showCollection('Browse');
        } else if (action) {
            workspace.openPaper(openingPaper.id);
            workspace.goTo(4);

            if (action === 'citations') {
                workspace.showSide('Citations');
            } else if (action === 'notes') {
                workspace.showSide('Notes');
            }
        }

        await tick();
        playground.scrollIntoView({ block: 'start' });
        terminal.focusPane();
    }

    async function reset() {
        const fresh = new Workspace();
        fresh.expanded = workspace.expanded;
        session.current = fresh;
        await start();
    }
</script>

<svelte:head>
    <title>Didakt — Research papers in your terminal</title>
    <meta
        name="description"
        content="Find papers on arXiv, OpenAlex and Europe PMC. Read PDFs, follow citations and take notes in your terminal. Try Didakt with six open-access studies."
    />
</svelte:head>

<section inert={workspace.expanded} class="wrap intro" aria-labelledby="intro-title">
    <div class="summary">
        <h1 id="intro-title">Research papers<br /><em>in your terminal.</em></h1>
        <p>
            Search arXiv, OpenAlex and Europe PMC. Read PDFs, follow citations and keep your notes beside the
            paper.
        </p>
        <div class="start">
            <button class="button" onclick={() => start()}>Try the playground <ArrowDown size={18} /></button>
            <Command command={brew} />
        </div>
    </div>
    <figure class="raven">
        <img
            src="/raven.webp"
            width="920"
            height="775"
            alt="A raven perched above a rocky coastline, from an 1849 natural history book"
        />
    </figure>
</section>

<section
    class={['wrap', 'playground', { expanded: workspace.expanded }]}
    id="playground"
    aria-label="Playground"
    bind:this={playground}
>
    <div class="demo-heading">
        <h2>Playground</h2>
        <p>Six sample papers. Scripted answers. Reload to reset.</p>
        <div class="tools">
            <button
                aria-label="Reset playground"
                title="Reset playground"
                onclick={() => (workspace.dialog = 'reset')}
            >
                <RotateCcw size={16} /> <span>Reset</span>
            </button>
            <button
                aria-label={workspace.expanded ? 'Exit expanded view' : 'Expand playground'}
                title={workspace.expanded ? 'Exit expanded view' : 'Expand playground'}
                onclick={() => (workspace.expanded = !workspace.expanded)}
            >
                {#if workspace.expanded}
                    <Minimize2 size={17} /> <span>Restore</span>
                {:else}
                    <Maximize2 size={17} /> <span>Expand</span>
                {/if}
            </button>
        </div>
    </div>
    {#key workspace}
        <Terminal {workspace} onreset={reset} bind:this={terminal} />
    {/key}
</section>

<div class="wrap below" inert={workspace.expanded}>
    <section class="paths" aria-labelledby="paths-title">
        <div class="experiment">
            <h2 id="paths-title">Which objects<br /> <em>raise the water?</em></h2>
            <figure>
                <button onclick={() => start('figure')} aria-label="Read figure 1 on page 4">
                    <img
                        src="/papers/experiments.jpg"
                        width="1345"
                        height="1266"
                        loading="lazy"
                        alt="Six setups for testing how crows use objects to raise a floating reward in a tube of water"
                    />
                </button>
                <figcaption>
                    Figure 1 from <a
                        href="https://doi.org/10.1371/journal.pone.0092895"
                        target="_blank"
                        rel="noreferrer"
                    >
                        Jelbert et al. (2014)
                    </a>,
                    <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noreferrer">
                        CC BY 4.0
                    </a>
                </figcaption>
            </figure>
        </div>
        <div class="descriptions">
            <article>
                <h3>Find a study</h3>
                <p>
                    A crow can reach floating food by dropping stones into a tube of water. Can it tell which
                    objects will sink? Search for “Jelbert” to find the experiment.
                </p>
                <button class="text-link" onclick={() => start('browse')}>
                    Browse the sample library <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Follow a citation</h3>
                <p>
                    Jelbert’s team hid the connection between two tubes. The crows struggled. Open <strong>
                        Cited by
                    </strong> to see how Logan’s team changed the test.
                </p>
                <button class="text-link" onclick={() => start('citations')}>
                    Explore citations <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Compare the results</h3>
                <p>
                    Keep a note beside the figure. Add both papers to a project and export the references as
                    BibTeX.
                </p>
                <button class="text-link" onclick={() => start('notes')}>
                    Open paper notes <ArrowRight size={18} />
                </button>
            </article>
        </div>
    </section>

    <section id="install" aria-labelledby="install-title">
        <div>
            <h2 id="install-title">Install Didakt</h2>
            <p>For macOS and Linux</p>
        </div>
        <div class="methods">
            <div class="choices" role="group" aria-label="Installation method">
                {#each ['Homebrew', 'Cargo', 'Download'] as method}
                    <button aria-pressed={method === install} onclick={() => (install = method)}>
                        {method}
                    </button>
                {/each}
            </div>
            {#if install === 'Homebrew'}
                <Command command={brew} />
                <p>Homebrew installs the MuPDF tools that Didakt uses to render PDFs.</p>
            {:else if install === 'Cargo'}
                <Command command={cargo} />
                <p>
                    Install Rust and <code>mutool</code> first. Linux builds also need the D-Bus development
                    files and <code>pkg-config</code>.
                </p>
            {:else}
                <a
                    class="button"
                    href={repository + '/releases/tag/' + release}
                    target="_blank"
                    rel="noreferrer"
                >
                    Download {release}
                    <ExternalLink size={16} />
                </a>
                <p>
                    Choose the archive for your operating system and processor. Put <code>didakt</code> and
                    <code>mutool</code> on your PATH.
                </p>
            {/if}
            <p>Run <code>didakt</code> to open your library.</p>
            <a class="text-link" href="/docs/#install">Setup and terminal support <ArrowRight size={18} /></a>
        </div>
    </section>
</div>

<style>
    .intro {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: clamp(32px, 3.35vw, 54px) 0 clamp(25px, 2.8vw, 46px);
    }

    h1 {
        font-size: clamp(60px, 6.6vw, 94px);
        line-height: 0.98;
        letter-spacing: -0.045em;
    }

    em {
        font-weight: 430;
        color: var(--jade);
    }

    .summary {
        flex: 1;
        padding-top: 10px;
    }

    .summary p {
        max-width: 553px;
        margin: 17px 0 26px;
        font-size: clamp(20px, 1.62vw, 23px);
        line-height: 1.38;
        color: var(--secondary);
    }

    .start {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 13px;
    }

    .raven {
        width: 36%;
        max-width: 425px;
        margin: -12px 3% -12px 2%;
        mix-blend-mode: multiply;
    }

    figure img {
        height: auto;
        width: 100%;
    }

    .experiment figure {
        margin: 28px 0 0;
        max-width: 410px;
    }

    .experiment button {
        mix-blend-mode: multiply;
        display: block;
        padding: 0;
    }

    figcaption {
        margin-top: 14px;
        font-size: 16px;
        color: var(--secondary);
    }

    figcaption a {
        color: var(--jade);
        text-underline-offset: 3px;
    }

    .playground {
        display: flex;
        flex-direction: column;
        scroll-margin-top: 6px;
    }

    .demo-heading,
    .tools,
    .tools button {
        display: flex;
        align-items: center;
    }

    .demo-heading {
        flex: none;
        gap: 21px;
        margin-bottom: 12px;
    }

    .demo-heading h2 {
        padding-top: 5px;
        font-size: 31px;
        letter-spacing: -0.03em;
    }

    .demo-heading p {
        font-size: 16px;
        color: var(--muted);
    }

    .tools {
        margin-left: auto;
        gap: 9px;
    }

    .tools button {
        min-height: 40px;
        gap: 8px;
        padding: 0 10px;
        border-radius: 6px;
        font-size: 16px;
        font-weight: 550;
    }

    .tools button:hover {
        color: var(--jade);
        background: var(--tint);
    }

    .expanded {
        position: fixed;
        z-index: 25;
        inset: 0;
        width: 100%;
        height: 100dvh;
        background: black;
    }

    .expanded .demo-heading {
        margin: 0;
        padding: 4px 14px;
        background: var(--paper);
    }

    .expanded h2 {
        font-size: 24px;
    }

    :global(body:has(.expanded)) {
        overflow: hidden;
    }

    .below {
        margin-top: clamp(72px, 8vw, 124px);
    }

    .below section {
        display: grid;
        grid-template-columns: 1fr 1.1fr;
        gap: 50px;
        padding: clamp(54px, 6vw, 92px) 0;
        border-top: 1px solid var(--rule);
    }

    .below h2 {
        font-size: clamp(40px, 4.25vw, 63px);
        line-height: 1;
    }

    h3 {
        font-size: 32px;
    }

    .below p {
        max-width: 56ch;
        margin: 10px 0;
        color: var(--secondary);
        font-size: 20px;
    }

    article + article {
        margin-top: 30px;
        padding-top: 34px;
        border-top: 1px solid var(--rule);
    }

    .methods {
        min-width: 0;
    }

    .choices {
        display: flex;
        gap: clamp(16px, 2vw, 30px);
        margin-bottom: 22px;
        border-bottom: 1px solid var(--rule);
    }

    .choices button {
        padding: 4px 0 11px;
        border-bottom: 3px solid transparent;
    }

    .choices [aria-pressed='true'],
    .choices button:hover {
        color: var(--jade);
        border-color: currentColor;
    }

    .methods p {
        font-size: 18px;
        margin-top: 18px;
    }

    code {
        font-size: 0.85em;
        color: var(--ink);
    }

    @media (min-width: 960px) and (max-height: 850px) {
        .intro {
            padding-block: 24px 28px;
        }

        h1 {
            font-size: clamp(60px, min(6.3vw, 10vh), 82px);
        }

        .raven {
            max-width: 40vh;
        }

        .summary p {
            margin: 12px 0 18px;
            font-size: 20px;
        }
    }

    @media (max-width: 1110px) {
        .summary p {
            max-width: 450px;
        }

        .raven {
            margin-right: 0;
        }
    }

    @media (max-width: 900px) {
        .demo-heading {
            flex-wrap: wrap;
            gap: 2px 10px;
        }

        .demo-heading p {
            order: 1;
            width: 100%;
        }

        .expanded p {
            display: none;
        }

        .below section {
            grid-template-columns: 1fr;
            gap: 28px;
        }

        .experiment {
            display: flex;
            justify-content: space-between;
            align-items: center;
            gap: 18px;
        }

        .experiment figure {
            flex: none;
            width: 40%;
            margin: 0;
        }

        .below h2 br {
            display: none;
        }
    }

    @media (max-width: 740px) {
        .raven {
            display: none;
        }

        .summary {
            min-width: 0;
        }

        .summary p {
            max-width: 520px;
            margin-block: 10px 21px;
            font-size: 19px;
        }

        h1 {
            font-size: clamp(42px, 11.6vw, 68px);
        }

        .start {
            gap: 10px;
        }

        .playground {
            width: calc(100% - 16px);
        }

        .demo-heading {
            padding-inline: calc(var(--edge) - 8px);
            margin-bottom: 9px;
        }

        .demo-heading p {
            font-size: 15px;
            line-height: 1.3;
        }

        .tools {
            gap: 2px;
        }

        .tools button {
            min-width: 40px;
            justify-content: center;
        }

        .expanded {
            width: 100%;
        }
    }

    @media (max-width: 560px) {
        .experiment {
            display: block;
        }

        .experiment figure {
            width: 100%;
            margin-top: 26px;
        }

        .tools span {
            display: none;
        }

        .tools :global(svg) {
            width: 18px;
        }

        .start > :global(*) {
            width: 100%;
        }

        .below p {
            font-size: 18px;
        }
    }

    @media (max-height: 540px) and (orientation: landscape) {
        .expanded .demo-heading {
            padding: 0 14px;
        }

        .expanded .tools button {
            min-height: 34px;
        }
    }
</style>
