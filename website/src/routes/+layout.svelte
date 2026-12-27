<script lang="ts">
    import { ArrowDownToLine, ArrowUpRight, Menu, X } from '@lucide/svelte';
    import { tick } from 'svelte';
    import { afterNavigate } from '$app/navigation';
    import { page } from '$app/state';
    import wordmark from '../../../assets/didakt-light.svg?no-inline';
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
            GitHub <ArrowUpRight size={16} />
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
        <a href="/credits/">Papers and credits</a>
        <a href={repository + '/blob/main/LICENSE'} target="_blank" rel="noreferrer">MIT license</a>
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
        text-underline-offset: 5px;
    }

    nav a:hover,
    nav a[aria-current] {
        color: var(--jade);
        text-decoration: underline;
    }

    .menu {
        display: none;
    }

    @media (max-width: 760px) {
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
            box-shadow: 0 12px 24px #10252014;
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
