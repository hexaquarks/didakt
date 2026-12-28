<script lang="ts">
    import { ArrowDown, ArrowRight, Maximize2, Minimize2, RotateCcw } from '@lucide/svelte';
    import { tick } from 'svelte';
    import { afterNavigate, replaceState } from '$app/navigation';
    import { page } from '$app/state';
    import Cover from '../lib/motion/Cover.svelte';
    import Trail from '../lib/motion/Trail.svelte';
    import Command from '../lib/components/Command.svelte';
    import StudyFigure from '../lib/components/StudyFigure.svelte';
    import { openingPaper } from '../lib/playground/papers';
    import Terminal from '../lib/playground/Terminal.svelte';
    import { useSession, Workspace } from '../lib/playground/workspace.svelte';
    import { brew, examples, type Example } from '../lib/site';

    const session = useSession();
    let workspace = $derived(session.current);
    let terminal = $state<Terminal>()!;
    let playground = $state<HTMLElement>()!;
    const styles = { flight: 'Paper plane', raven: 'Origami raven', still: 'Original' };
    let motion = $state('flight');
    let comparing = $state(false);

    function preview(style: string) {
        motion = style;
        const url = new URL(page.url.href);
        url.searchParams.set('motion', style);
        replaceState(url, page.state);
    }

    afterNavigate(({ to }) => {
        const choice = to?.url.searchParams.get('motion');
        if (choice && Object.hasOwn(styles, choice)) {
            comparing = true;
            motion = choice;
        }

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
        const animate =
            action === undefined &&
            motion !== 'still' &&
            !matchMedia('(prefers-reduced-motion: reduce)').matches;
        playground.scrollIntoView({ block: 'start', behavior: animate ? 'smooth' : 'instant' });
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
    {#if comparing}
        <div class="versions" role="group" aria-label="Motion preview">
            {#each Object.entries(styles) as [key, label]}
                <button aria-pressed={motion === key} onclick={() => preview(key)}>{label}</button>
            {/each}
        </div>
    {/if}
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
            <a class="text-link" href="#walkthrough">Walkthrough <ArrowDown size={16} /></a>
        </div>
    </div>
    <figure class="raven">
        {#key motion}
            <Cover mode={motion} {playground} />
        {/key}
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
    {#if !workspace.expanded}
        <p class="disclosure">Sample library with scripted chat. Reloading clears edits.</p>
    {/if}
</section>

<div class="wrap below" inert={workspace.expanded}>
    <section id="install" aria-labelledby="install-title">
        <h2 id="install-title">Install Didakt</h2>
        <div class="methods">
            <Command command={brew} />
            <a class="text-link" href="/docs/#install">Other installation options <ArrowRight size={18} /></a>
        </div>
    </section>

    <section class="paths" id="walkthrough" aria-labelledby="paths-title">
        <div class="experiment">
            <h2 id="paths-title">Playground walkthrough</h2>
            <p>
                Can crows solve Aesop’s puzzle? Use Didakt to compare two studies of how crows reach food
                floating in a tube.
            </p>
            <StudyFigure openPage={start} />
        </div>
        <div class={['descriptions', { guided: motion !== 'still' }]}>
            {#if motion !== 'still'}<Trail mode={motion} />{/if}
            <article>
                <h3>Find a study</h3>
                <p>
                    Sarah Jelbert’s team gave six crows stones to drop into tubes. Open the paper to see which
                    tubes the birds chose.
                </p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('browse')}>
                    Find Jelbert’s papers <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Follow a citation</h3>
                <p>
                    The crows struggled when a hidden pipe connected two tubes. Find Corina Logan’s follow-up
                    under “Cited by” to see how her team changed the test.
                </p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('citations')}>
                    Explore citations <ArrowRight size={18} />
                </button>
            </article>
            <article>
                <h3>Compare the results</h3>
                <p>Record what changed between the trials and link your note to the page with the results.</p>
                <button class="text-link" disabled={!session.ready} onclick={() => start('notes')}>
                    Open paper notes <ArrowRight size={18} />
                </button>
            </article>
        </div>
    </section>
</div>

<style>
    .intro {
        position: relative;
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: clamp(48px, 4.5vw, 72px) 0 clamp(56px, 5vw, 80px);
    }

    h1 {
        font-size: clamp(41px, 4.55vw, 65px);
        line-height: 1.12;
        font-weight: 680;
        letter-spacing: -0.04em;
    }

    .prompt {
        display: inline-block;
        color: var(--accent);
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
        color: var(--accent);
    }

    .summary {
        flex: 1;
    }

    .summary p {
        max-width: 590px;
        margin: 24px 0 32px;
        font-size: clamp(15px, 1.23vw, 18px);
        line-height: 1.58;
        color: var(--secondary);
    }

    .start {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: 28px;
    }

    .raven {
        width: 34%;
        max-width: 400px;
        margin: 0 3% 0 2%;
    }

    .versions {
        position: absolute;
        top: 10px;
        left: 0;
        display: flex;
        gap: 4px;
    }

    .versions button {
        font-size: 13px;
        color: var(--secondary);
        min-height: 34px;
        padding: 0 12px;
        border-radius: 5px;
    }

    .versions button[aria-pressed='true'] {
        background: var(--tint);
        color: var(--accent);
    }

    @media (max-width: 380px) {
        .versions button {
            padding-inline: 5px;
            font-size: 12px;
        }
    }

    .versions button:hover {
        color: var(--accent);
    }

    .intro:has(.versions) {
        padding-top: max(68px, 5vw);
    }

    .guided {
        position: relative;
        padding-left: 84px;
    }
    .guided h3 {
        transition: color 200ms ease;
    }
    .guided article:global(.current) h3 {
        color: var(--accent);
    }
    .guided article + article {
        padding-top: clamp(52px, 8vh, 96px);
        margin-top: 0;
        border: 0;
    }
    @media (max-width: 960px) {
        .guided {
            padding-left: 54px;
        }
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
        gap: 16px;
        margin-bottom: 16px;
    }

    .demo-heading h2 {
        font-size: 24px;
        letter-spacing: -0.03em;
    }

    .disclosure {
        margin-top: 12px;
        font-size: 13px;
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
        color: var(--accent);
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
        margin-top: clamp(48px, 5vw, 80px);
    }

    .below section {
        display: grid;
        grid-template-columns: minmax(0, 1fr) minmax(0, 1.1fr);
        gap: 50px;
        padding: clamp(54px, 6vw, 92px) 0;
        border-top: 1px solid var(--rule);
    }

    .below h2 {
        font-size: clamp(29px, 3.1vw, 45px);
        line-height: 1.12;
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

    .methods a {
        margin-top: 16px;
    }

    .experiment p {
        margin-top: 20px;
    }

    @media (min-width: 960px) and (max-height: 850px) {
        .intro {
            padding-block: 44px 56px;
        }

        h1 {
            font-size: clamp(41px, min(4.55vw, 8vh), 64px);
        }

        .raven {
            max-width: 40vh;
        }

        .summary p {
            margin: 20px 0 28px;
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
            padding-block: 36px 48px;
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
            margin: 18px 0 24px;
            font-size: clamp(14px, 3.3vw, 16px);
            line-height: 1.5;
            text-wrap: pretty;
        }

        .raven {
            grid-column: 2;
            grid-row: 1 / span 2;
            margin: 0;
            width: 100%;
        }

        .start {
            grid-column: 1 / -1;
            position: relative;
            z-index: 1;
            background: var(--paper);
            gap: 16px;
        }

        .playground {
            width: calc(100% - 16px);
        }

        .demo-heading {
            padding-inline: calc(var(--edge) - 8px);
            margin-bottom: 12px;
        }

        .disclosure {
            padding-inline: calc(var(--edge) - 8px);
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
    }

    @media (max-width: 560px) {
        .tools span {
            display: none;
        }

        .tools :global(svg) {
            width: 18px;
        }

        .start {
            gap: 12px;
        }

        .start .button {
            padding-inline: 12px;
        }

        .start a {
            font-size: 14px;
            min-height: 44px;
        }
    }

    @media (max-width: 370px) {
        .start {
            gap: 8px;
        }

        .start a,
        .start .button {
            font-size: 13px;
        }

        .start :global(svg) {
            display: none;
        }

        .start .button {
            padding-inline: 10px;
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
