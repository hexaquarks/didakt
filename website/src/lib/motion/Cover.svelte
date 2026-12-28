<script lang="ts">
    import Fold from './Fold.svelte';

    let { mode, playground }: { mode: string; playground: HTMLElement } = $props();
    let cover: HTMLElement;
    let glider = $state<HTMLElement>()!;

    $effect(() => {
        if (mode === 'still' || !playground) {
            return;
        }

        const reduced = matchMedia('(prefers-reduced-motion: reduce)');
        const heading = playground.querySelector('h2')!;
        const tools = playground.querySelector('.tools')!;
        const events = new AbortController();
        const { signal } = events;
        let frame = 0;
        let tilt = 0;
        let launch = -Infinity;
        let landed = false;

        function draw(now: number) {
            frame = 0;
            if (reduced.matches) {
                glider.style.transform = '';
                return;
            }

            const top = playground.getBoundingClientRect().top;
            const distance = Math.max(160, top + scrollY - innerHeight * 0.36);
            const progress = Math.min(1, Math.max(0, scrollY / distance));
            if (landed && progress === 1) {
                return;
            }
            landed = progress === 1;

            const box = cover.getBoundingClientRect();
            const left = heading.getBoundingClientRect().right;
            const right = tools.getBoundingClientRect().left;
            const small = Math.min(72, Math.max(32, right - left - 12));
            const landingX = (left + right) / 2;
            const landingY = playground.querySelector('.terminal')!.getBoundingClientRect().top;
            const t = progress * progress * (3 - 2 * progress);
            const arc = Math.sin(Math.PI * t);
            const scale = (1 - t) ** 2 * (1 - small / box.width) + small / box.width;

            const elapsed = Math.max(0, now - launch);
            const lifting = progress === 0 && elapsed < 650;
            const jump = lifting ? Math.sin((Math.PI * elapsed) / 650) : 0;
            const dx = (landingX - box.left - box.width / 2) * t * t;
            const dy = (landingY - box.top - box.height * 0.8) * t;
            const lift = dy - box.height * (arc * 0.32 + jump * 0.13);
            const bank = tilt * (1 - t) - 35 * arc + 12 * jump;
            glider.style.transform = `translate(${dx}px,${lift}px) scale(${scale}) rotate(${bank}deg)`;
            if (lifting) {
                schedule();
            }
        }

        function schedule() {
            if (!frame) {
                frame = requestAnimationFrame(draw);
            }
        }

        function resize() {
            landed = false;
            schedule();
        }

        const observer = new ResizeObserver(resize);
        observer.observe(cover);
        observer.observe(playground);
        window.addEventListener('scroll', schedule, { passive: true, signal });
        window.addEventListener('resize', resize, { signal });
        reduced.addEventListener('change', resize, { signal });
        cover.addEventListener(
            'pointermove',
            (event) => {
                const box = cover.getBoundingClientRect();
                tilt = ((event.clientY - box.top) / box.height - 0.5) * 16;
                schedule();
            },
            { signal }
        );
        cover.addEventListener(
            'pointerleave',
            () => {
                tilt = 0;
                schedule();
            },
            { signal }
        );
        cover.addEventListener(
            'pointerdown',
            () => {
                launch = performance.now();
                schedule();
            },
            { signal }
        );

        return () => {
            cancelAnimationFrame(frame);
            events.abort();
            observer.disconnect();
        };
    });
</script>

<div bind:this={cover} class="cover">
    {#if mode === 'still'}
        <svg aria-hidden="true" width="0" height="0">
            <filter id="raven-ink" color-interpolation-filters="sRGB">
                <!-- Drop the white paper and keep the dark feathers against a lighter coast. -->
                <feColorMatrix type="luminanceToAlpha" />
                <feComponentTransfer result="ink">
                    <feFuncA type="table" tableValues="0 .11 .28 .53 .78 .94 .87 .64 .4 .19 0" />
                </feComponentTransfer>
                <feFlood flood-color="#abcbdf" />
                <feComposite in2="ink" operator="in" />
            </filter>
        </svg>
        <img src="/raven.webp" width="920" height="775" alt="A raven above a rocky coastline" />
    {:else}
        <div class="glider" bind:this={glider}><Fold {mode} /></div>
    {/if}
</div>

<style>
    .cover {
        aspect-ratio: 920/775;
    }
    .glider {
        width: 100%;
        height: 100%;
        transform-origin: 50% 80%;
        pointer-events: none;
    }
    img {
        width: 100%;
        height: auto;
        filter: url(#raven-ink);
    }
</style>
