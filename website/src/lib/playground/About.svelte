<script lang="ts">
    import { onMount } from 'svelte';
    import wordmark from '../../../../docs/assets/didakt-dark.svg?no-inline';
    import { repository } from '../site';

    let { close }: { close: () => void } = $props();
    const version = import.meta.env.DIDAKT_VERSION;
    const site = 'https://didakt.vercel.app/';
    const links = {
        GitHub: repository,
        Releases: repository + '/releases',
        Website: site,
        Docs: site + 'docs/'
    };
    let status = $state('Checking for updates…');

    async function check(signal: AbortSignal) {
        try {
            const response = await fetch('https://api.github.com/repos/hexaquarks/didakt/releases/latest', {
                signal,
                referrerPolicy: 'no-referrer'
            });
            if (!response.ok) {
                throw new Error('Release unavailable');
            }

            const { tag_name } = await response.json();
            if (typeof tag_name !== 'string' || !/^v?\d+\.\d+\.\d+$/.test(tag_name)) {
                throw new Error('Invalid release');
            }

            const latest = tag_name.replace(/^v/, '');
            const newer = latest.localeCompare(version, 'en', { numeric: true }) > 0;
            status = newer ? 'v' + latest + ' available' : '✓ Up to date';
        } catch {
            status = 'Check failed';
        }
    }

    onMount(() => {
        const request = new AbortController();
        const timeout = setTimeout(() => request.abort(), 6000);
        void check(request.signal);
        return () => {
            clearTimeout(timeout);
            request.abort();
        };
    });
</script>

<div class="about">
    <div class="heading">
        <strong id="overlay-title">About Didakt</strong>
        <button aria-label="Close dialog" onclick={close}>Close</button>
    </div>
    <img src={wordmark} alt="About Didakt" />
    <strong>Didakt v{version}</strong>
    <span role="status" class={{ current: status === '✓ Up to date' }}>{status}</span>
    <p>Find, read and organize research papers in your terminal.</p>
    <div class="links">
        {#each Object.entries(links) as [name, url]}
            <a href={url} target="_blank" rel="noopener noreferrer">{name}</a>
        {/each}
    </div>
</div>

<style>
    .about {
        text-align: center;
    }
    .heading,
    .links {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 1ch;
    }
    .links {
        justify-content: center;
        flex-wrap: wrap;
    }
    img {
        width: min(29ch, 100%);
        margin: 0.5lh auto 0;
        display: block;
    }
    span {
        margin-left: 1ch;
        color: var(--muted-terminal);
        display: inline-block;
    }
    .current {
        color: var(--lime);
    }
    p {
        margin: 1lh 0;
    }
    a,
    button {
        padding: 0.4em 1.5ch;
        border-radius: 5px;
        background: var(--select);
        color: var(--cyan);
    }
    :is(a, button):focus {
        color: black;
        background: var(--cyan);
    }
    :is(a, button):hover {
        filter: brightness(1.2);
    }
</style>
