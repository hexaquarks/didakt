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
                <ul>
                    {#each release.highlights as highlight}
                        <li>{highlight}</li>
                    {/each}
                </ul>
            </div>
        </section>
    {/each}
</div>

<style>
    .changelog {
        max-width: 1020px;
        padding-block: clamp(30px, 5.6vw, 82px) 48px;
    }

    h1 {
        margin-bottom: 36px;
        font-size: clamp(31px, 3.95vw, 54px);
        letter-spacing: -0.04em;
    }

    section {
        display: grid;
        grid-template-columns: 1fr 3fr;
        gap: clamp(30px, 4vw, 64px);
        padding-block: 40px;
        border-top: 1px solid var(--rule);
    }

    h2 {
        font-size: clamp(24px, 2.3vw, 32px);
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

    ul {
        padding-left: 1.3em;
        font-size: clamp(15px, 1.15vw, 16px);
    }

    li::marker {
        color: var(--accent);
    }

    li + li {
        margin-top: 10px;
    }

    @media (max-width: 760px) {
        section {
            grid-template-columns: 1fr;
            gap: 14px;
            padding-block: 28px;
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
