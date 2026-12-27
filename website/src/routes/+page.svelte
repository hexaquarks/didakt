<script lang="ts">
    import { ArrowDown, ArrowRight, ExternalLink, Maximize2, Minimize2, RotateCcw } from '@lucide/svelte';
    import { tick } from 'svelte';
    import { afterNavigate } from '$app/navigation';
    import Command from '../lib/components/Command.svelte';
    import StudyFigure from '../lib/components/StudyFigure.svelte';
    import { openingPaper } from '../lib/playground/papers';
    import Terminal from '../lib/playground/Terminal.svelte';
    import { useSession, Workspace } from '../lib/playground/workspace.svelte';
    import { brew, cargo, examples, release, repository, type Example } from '../lib/site';

    const session = useSession();
    let workspace = $derived(session.current);
    let terminal = $state<Terminal>()!;
    let playground: HTMLElement;
    let install = $state('Homebrew');

    afterNavigate(({ to }) => {
        if (to?.url.hash !== '#playground') {
            return;
        }
        const example = examples.find((name) => name === to.url.searchParams.get('demo'));
        if (example) {
            void start(example);
        }
    });

    async function start(action?: Example | number) {
        if (action === 'browse') {
            workspace.showCollection('Browse');
            workspace.provider = 'All providers';
            workspace.search = 'Jelbert';
            workspace.feedSort = 'Best match';
        } else if (action !== undefined) {
            workspace.openPaper(openingPaper.id);
            workspace.reading.drawer = undefined;
            workspace.goTo(typeof action === 'number' ? action : 4);

            if (action === 'sections') {
                workspace.reading.filter = '';
                // Let a previous drawer finish observing the jump before mounting this example.
                await tick();
                workspace.reading.drawer = 'Sections';
            } else if (action === 'citations') {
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
        <h1 id="intro-title">
            <span aria-hidden="true" class="prompt">❯</span>Research papers<br />
            <em>in your terminal<span aria-hidden="true" class="cursor"></span></em>
        </h1>
        <p>
            Search arXiv, OpenAlex and Europe PMC. Read PDFs, follow citations and keep your notes beside the
            paper.
        </p>
        <div class="start">
            <button class="button" disabled={!session.ready} onclick={() => start()}>
                Try the playground <ArrowDown size={18} />
            </button>
            <Command command={brew} />
        </div>
    </div>
    <figure class="raven">
        <img src="/raven.webp" width="920" height="775" alt="A raven perched above a rocky coastline" />
        <figcaption>
            <i lang="la">Corvus corax</i>
            <span>P. H. Gosse, 1849</span>
        </figcaption>
    </figure>
</section>

<section
    class={['wrap', 'playground', { expanded: workspace.expanded }]}
    id="playground"
    inert={!session.ready}
    aria-label="Playground"
    bind:this={playground}
>
    <div class="demo-heading">
        <h2>Playground</h2>
        <p>Six published papers. Fictional samples and scripted answers. Reload to reset.</p>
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
            <h2 id="paths-title">Can crows solve<br /> <em>Aesop’s puzzle?</em></h2>
            <StudyFigure openPage={start} />
        </div>
        <div class="descriptions">
            <article>
                <h3>Find a study</h3>
                <p>
                    Aesop’s crow dropped stones into a pitcher to get a drink. In Sarah Jelbert’s study, six
                    New Caledonian crows worked for a cube of meat on a cork.
                </p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('browse')}>
                    Find Jelbert’s papers <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Follow a citation</h3>
                <p>
                    In experiment F, a hidden pipe connected two tubes. The birds did no better than chance.
                    Corina Logan’s team changed the test. Did any of the crows solve it?
                </p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('citations')}>
                    Explore citations <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Compare the results</h3>
                <p>
                    Note what changed between the two studies. Save both papers in a project to export their
                    references as BibTeX.
                </p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('notes')}>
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
                    <button
                        disabled={!session.ready}
                        aria-pressed={method === install}
                        onclick={() => (install = method)}
                    >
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
        font-size: clamp(41px, 4.55vw, 65px);
        line-height: 1.12;
        font-weight: 680;
        letter-spacing: -0.045em;
    }

    .prompt {
        display: inline-block;
        color: var(--jade);
        font-size: 0.81em;
        margin-right: 0.34em;
        user-select: none;
    }

    .cursor {
        display: inline-block;
        background: currentColor;
        width: 0.5em;
        height: 0.95em;
        margin-left: 0.11em;
        vertical-align: -0.115em;
    }

    @media (prefers-reduced-motion: no-preference) {
        .cursor {
            animation: blink 1.1s step-end 3;
        }

        .start:has(.button:hover) :global(svg) {
            transition: transform 150ms ease;
        }

        .start .button:hover :global(svg) {
            transform: translateY(2px);
        }
    }

    @keyframes blink {
        50% {
            opacity: 0;
        }
    }

    em {
        white-space: nowrap;
        font-weight: 540;
        font-style: normal;
        color: var(--jade);
    }

    .summary {
        flex: 1;
        padding-top: 10px;
    }

    .summary p {
        max-width: 590px;
        margin: 17px 0 26px;
        font-size: clamp(15px, 1.23vw, 18px);
        line-height: 1.58;
        color: var(--secondary);
    }

    .start {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 13px;
    }

    .raven {
        width: 34%;
        max-width: 400px;
        margin: -15px 3% -15px 2%;
        mix-blend-mode: multiply;
    }

    .raven figcaption {
        display: flex;
        justify-content: center;
        align-items: center;
        margin-top: 12px;
        font: 14px/1.3 var(--mono);
        color: var(--ink);
        white-space: nowrap;
    }

    .raven span {
        display: flex;
        align-items: center;
        font: 12px var(--mono);
        color: var(--secondary);
    }

    .raven span::before {
        content: '';
        width: clamp(18px, 4vw, 50px);
        height: 1px;
        margin-inline: clamp(8px, 1vw, 14px);
        background: var(--rule);
    }

    .raven img {
        display: block;
        height: auto;
        width: 100%;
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
        font-size: 24px;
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
        font-size: 14px;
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
        font-size: clamp(29px, 3.1vw, 45px);
        line-height: 1;
    }

    h3 {
        font-size: 25px;
    }

    .below p {
        max-width: 56ch;
        margin: 10px 0;
        color: var(--secondary);
        font-size: 16px;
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
            font-size: clamp(41px, min(4.55vw, 8vh), 64px);
        }

        .raven {
            max-width: 40vh;
        }

        .summary p {
            margin: 14px 0 22px;
            font-size: 16px;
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
        .raven span {
            display: none;
        }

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
            gap: 32px;
        }

        #install {
            grid-template-columns: 1fr;
        }

        .below p {
            font-size: 18px;
        }

        h3 {
            font-size: 28px;
        }

        article + article {
            margin-top: 24px;
            padding-top: 24px;
        }
    }

    @media (max-width: 740px) {
        .intro {
            display: grid;
            grid-template-columns: minmax(0, 1fr) 31%;
            column-gap: 4%;
            padding-block: 28px 23px;
        }

        .summary {
            display: contents;
        }

        h1 {
            font-size: clamp(20px, 5.6vw, 40px);
            padding-top: 6px;
        }

        .summary p {
            grid-column: 1;
            margin: 15px 0 20px;
            font-size: clamp(14px, 3.3vw, 16px);
            line-height: 1.32;
            text-wrap: pretty;
        }

        .raven {
            grid-column: 2;
            grid-row: 1 / span 2;
            margin: 0;
            width: 100%;
        }

        .raven figcaption {
            margin-top: 6px;
            font-size: clamp(11px, 2.9vw, 15px);
        }

        .start {
            grid-column: 1 / -1;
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

        .below .paths {
            grid-template-columns: 1fr;
        }

        .below h2 br {
            display: none;
        }
    }

    @media (max-width: 560px) {
        .start :global(.command) {
            display: none;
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
    }

    @media (max-width: 499px) {
        h1 {
            grid-column: 1 / -1;
            font-size: clamp(24px, 8.45vw, 42px);
        }

        .raven {
            grid-row: 2;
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
