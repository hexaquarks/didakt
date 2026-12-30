<script lang="ts">
    import { ArrowUpRight } from '@lucide/svelte';
    import { releases } from '../../lib/releases';
    import { repository } from '../../lib/site';

    const publicationDate = new Intl.DateTimeFormat('en-US', { dateStyle: 'long', timeZone: 'UTC' });
</script>

<svelte:head>
    <title>Changelog — Didakt</title>
    <meta
        name="description"
        content="New features and fixes in each Didakt release, with dates and downloads."
    />
</svelte:head>

<div class="wrap changelog">
    <h1>Changelog</h1>
    {#each releases as release (release.version)}
        <section id={release.version}>
            <header>
                <h2><a href={'#' + release.version}>{release.version}</a></h2>
                <time datetime={release.date}>{publicationDate.format(new Date(release.date))}</time>
                <a
                    class="text-link"
                    href={repository + '/releases/tag/' + release.version}
                    target="_blank"
                    rel="noreferrer"
                >
                    GitHub release<span class="sr-only"> for {release.version}</span>
                    <ArrowUpRight size={17} />
                </a>
            </header>
            <div>
                <h3>{release.title}</h3>
                {#each release.highlights as highlight}
                    <p>
                        {#if highlight.href}
                            <a href={highlight.href}>{highlight.topic}</a>
                        {:else}
                            <strong>{highlight.topic}</strong>
                        {/if}
                        {highlight.text}
                    </p>
                {/each}
            </div>
        </section>
    {/each}
</div>

<style>
    .changelog {
        max-width: 1080px;
        padding-block: clamp(30px, 5.6vw, 82px) 48px;
    }

    h1 {
        margin-bottom: clamp(32px, 3.6vw, 48px);
        font-size: clamp(31px, 3.95vw, 54px);
        letter-spacing: -0.04em;
    }

    section {
        --version-size: clamp(24px, 2.3vw, 32px);
        --version-width: clamp(174px, 19vw, 220px);
        --timeline-gap: clamp(26px, 3.4vw, 48px);
        --timeline-x: calc(var(--version-width) + var(--timeline-gap));
        position: relative;
        display: grid;
        grid-template-columns: var(--version-width) 1fr;
        gap: calc(2 * var(--timeline-gap));
    }

    section:not(:last-child) {
        padding-bottom: clamp(48px, 5vw, 68px);
    }

    section::before,
    section:not(:last-child)::after {
        content: '';
        position: absolute;
        top: calc(var(--version-size) * 0.6);
        left: var(--timeline-x);
    }

    section::before {
        width: 14px;
        height: 14px;
        border-radius: 50%;
        background: var(--accent);
        transform: translate(-50%, -50%);
        box-shadow: 0 0 0 5px var(--paper);
        z-index: 1;
    }

    section:not(:last-child)::after {
        width: 2px;
        height: 100%;
        background: var(--rule);
        transform: translateX(-50%);
    }

    @media (min-width: 761px) {
        header {
            text-align: right;
        }
    }

    h2 {
        font-size: var(--version-size);
        line-height: 1.2;
    }

    h2 a {
        color: inherit;
    }

    h2 a:hover,
    :target h2 a {
        color: var(--accent);
    }

    time {
        display: block;
        margin-top: 8px;
        color: var(--secondary);
    }

    h3 {
        margin-bottom: 18px;
        font-size: clamp(19px, 1.65vw, 23px);
        line-height: 1.4;
    }

    p {
        color: var(--secondary);
        font-size: clamp(15px, 1.15vw, 16px);
    }

    p + p {
        margin-top: 14px;
    }

    strong {
        color: var(--ink);
        font-weight: 600;
    }

    p a {
        font-weight: 600;
        text-decoration: underline;
        text-underline-offset: 3px;
        text-decoration-thickness: 1px;
    }

    p a:hover {
        color: var(--ink);
    }

    @media (max-width: 760px) {
        section {
            --timeline-x: 8px;
            grid-template-columns: 1fr;
            gap: 14px;
            padding-left: 30px;
        }

        header {
            display: grid;
            grid-template-columns: auto 1fr;
            align-items: center;
            gap: 0 16px;
        }

        time {
            margin: 0;
        }

        .text-link {
            grid-column: 1 / -1;
        }
    }
</style>
