<script lang="ts">
    import { ArrowDownToLine, Menu, X } from '@lucide/svelte';
    import { tick } from 'svelte';
    import { afterNavigate } from '$app/navigation';
    import { page } from '$app/state';
    import wordmark from '../../../docs/assets/didakt-dark.svg?no-inline';
    import { links, repository } from '../lib/site';
    import { setSession, Workspace } from '../lib/playground/workspace.svelte';
    import './site.css';

    let { children } = $props();
    let menuOpen = $state(false);
    let menuButton: HTMLButtonElement;
    let navigation: HTMLElement;

    const session = $state({ current: new Workspace(), ready: false });
    setSession(session);

    afterNavigate(() => {
        session.ready = true;
        menuOpen = false;
        session.current.expanded = false;
        session.current.dialog = undefined;
        session.current.prefix = false;
    });

    async function toggleMenu() {
        menuOpen = !menuOpen;
        if (menuOpen) {
            await tick();
            navigation.querySelector('a')?.focus();
        }
    }

    function dismissOutside(event: Event) {
        const target = event.target;
        if (
            menuOpen &&
            target instanceof Node &&
            !navigation.contains(target) &&
            !menuButton.contains(target)
        ) {
            menuOpen = false;
        }
    }

    function closeMenu(event: KeyboardEvent) {
        if (event.key === 'Escape' && menuOpen) {
            menuOpen = false;
            menuButton.focus();
        }
    }
</script>

<svelte:window onkeydown={closeMenu} onpointerdown={dismissOutside} onfocusin={dismissOutside} />

<a inert={session.current.expanded} class="skip" href="#main">Skip to content</a>
<header inert={session.current.expanded} class="wrap masthead">
    <a class="brand" href="/" aria-label="Didakt home">
        <img src={wordmark} alt="Didakt" width="1976" height="460" />
    </a>
    <nav bind:this={navigation} id="navigation" class={{ open: menuOpen }} aria-label="Main">
        {#each links as link}
            <a href={link.href} aria-current={page.url.pathname === link.href ? 'page' : undefined}>
                {link.label}
            </a>
        {/each}
        <a class="external" href={repository} target="_blank" rel="noreferrer">
            <svg aria-hidden="true" viewBox="0 0 16 16" width="18" height="18" fill="currentColor">
                <path
                    d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82A7.65 7.65 0 0 1 8 3.86c.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z"
                />
            </svg> GitHub
        </a>
    </nav>
    <a class="button small" href="/#install">
        <ArrowDownToLine size={17} /> Install
    </a>
    <button
        class="menu"
        disabled={!session.ready}
        aria-label={menuOpen ? 'Close menu' : 'Open menu'}
        aria-controls="navigation"
        aria-expanded={menuOpen}
        bind:this={menuButton}
        onclick={toggleMenu}
    >
        {#if menuOpen}<X />{:else}<Menu />{/if}
    </button>
</header>

<main id="main">
    {@render children()}
</main>

<footer inert={session.current.expanded} class="wrap site-footer">
    <a class="brand" href="/" aria-label="Didakt home">
        <img src={wordmark} alt="Didakt" width="1976" height="460" loading="lazy" />
    </a>
    <nav aria-label="Footer">
        <a href="/docs/">Docs</a>
        <a href="/shortcuts/">Shortcuts</a>
        <a href="/changelog/">Changelog</a>
        <a href="/licenses.txt" target="_blank" rel="noreferrer" data-sveltekit-reload>Licenses</a>
    </nav>
</footer>

<style>
    .masthead,
    .site-footer {
        position: relative;
        display: flex;
        align-items: center;
        padding: 22px 0;
        gap: clamp(20px, 3vw, 42px);
        border-bottom: 1px solid var(--rule);
    }

    .brand {
        display: flex;
        margin-right: auto;
    }

    .brand img {
        width: clamp(160px, 15vw, 200px);
        height: auto;
        margin-left: -5px;
    }

    .site-footer {
        padding: 38px 0 52px;
        border-bottom: none;
        border-top: 1px solid var(--rule);
        color: var(--secondary);
    }

    .site-footer img {
        width: 132px;
    }

    nav {
        display: flex;
        align-items: center;
        gap: clamp(20px, 2.6vw, 36px);
        font-size: 17px;
        font-weight: 550;
    }

    nav a {
        display: inline-flex;
        align-items: center;
        gap: 3px;
        padding: 8px 0;
        color: inherit;
        transition: color 150ms ease;
    }

    .external {
        gap: 8px;
    }

    nav a:hover,
    nav a[aria-current] {
        color: var(--accent);
    }

    .menu {
        display: none;
    }

    @media (max-width: 960px) {
        .masthead {
            gap: 12px;
            padding: 13px 0;
        }

        .masthead nav {
            display: none;
        }

        .masthead nav.open {
            position: absolute;
            z-index: 10;
            top: 100%;
            right: 0;
            display: grid;
            gap: 0;
            min-width: min(100%, 235px);
            padding: 12px 22px;
            border: 1px solid var(--rule);
            border-radius: 9px;
            background: var(--page);
            box-shadow: 0 12px 24px #0006;
        }

        .menu {
            display: grid;
            place-items: center;
            width: 42px;
            height: 42px;
            margin-right: -8px;
        }

        .brand img {
            width: clamp(121px, 38vw, 159px);
        }

        .site-footer {
            flex-direction: column;
            align-items: start;
            gap: 16px;
        }

        .site-footer nav {
            flex-wrap: wrap;
            gap: 4px 20px;
            font-size: 16px;
        }
    }
</style>
