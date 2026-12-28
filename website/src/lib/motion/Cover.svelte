<script lang="ts">
    import { paintBird, paintBooks } from './raven';
    import { engrave } from './typeset';

    let { mode, playground }: { mode: string; playground: HTMLElement } = $props();
    let cover: HTMLElement;
    let original: HTMLImageElement;
    let artwork: HTMLCanvasElement;
    let bird: HTMLCanvasElement;
    let painted = $state(false);

    $effect(() => {
        const flight = mode === 'flight';
        if (mode === 'still' || !playground) {
            return;
        }

        const reduced = matchMedia('(prefers-reduced-motion: reduce)');
        const compact = matchMedia('(max-width: 740px)');
        const ctx = bird.getContext('2d')!;
        let drawType: ReturnType<typeof engrave> | undefined;
        let pointerX = -1;
        let pointerY = -1;
        let frame = 0;
        let blink = false;
        let disposed = false;
        let lastProgress = -1;
        let hopStart = -Infinity;
        const heading = playground.querySelector('h2')!;
        const tools = playground.querySelector('.tools')!;

        function draw(now = performance.now()) {
            frame = 0;
            if (disposed || document.hidden) {
                return;
            }
            const top = playground.getBoundingClientRect().top;
            const distance = Math.max(160, top + scrollY - innerHeight * 0.36);
            const progress = reduced.matches ? 0 : Math.min(1, Math.max(0, scrollY / distance));

            if (progress === 1 && lastProgress === 1) {
                return;
            }
            lastProgress = progress;
            if (!flight) {
                original.style.opacity = String(Math.max(0, 0.58 - progress * 1.25));
                drawType?.(progress, pointerX, pointerY);
                return;
            }

            const box = cover.getBoundingClientRect();
            const left = heading.getBoundingClientRect().right;
            const right = tools.getBoundingClientRect().left;
            const small = Math.min(75, Math.max(32, right - left - 12));
            const landingX = (left + right) / 2;
            const landingY = playground.querySelector('.terminal')!.getBoundingClientRect().top;
            const t = progress * progress * (3 - 2 * progress);
            const arc = Math.sin(Math.PI * t);
            const scale = (1 - t) ** 2 * (1 - small / box.width) + small / box.width;
            // Travel down the outside edge until the bird clears the headline.
            const dx = (landingX - box.left - box.width * 0.43) * t * t;
            const dy = (landingY - box.top - (box.height * 69) / 88) * t - arc * box.height * 0.32;
            const look = pointerY < 0 ? 0 : (0.45 - pointerY) * 0.3;

            const elapsed = Math.max(0, now - hopStart);
            const hopping = !reduced.matches && progress === 0 && elapsed < 580;
            const jump = hopping ? Math.sin((Math.PI * elapsed) / 580) : 0;
            const lift = dy - jump * box.height * 0.13;
            const beat = hopping ? Math.cos(elapsed / 55) : Math.sin(t * Math.PI * 6);
            bird.style.transform = `translate(${dx}px,${lift}px) scale(${scale})`;
            paintBird(ctx, Math.max(arc, jump), beat, look, blink);
            if (hopping) {
                schedule();
            }
        }

        function schedule() {
            if (!frame) {
                frame = requestAnimationFrame(draw);
            }
        }

        function point(event: PointerEvent) {
            if (reduced.matches) {
                return;
            }
            const box = cover.getBoundingClientRect();
            pointerX = (event.clientX - box.left) / box.width;
            pointerY = (event.clientY - box.top) / box.height;
            schedule();
        }

        function resize() {
            lastProgress = -1;
            schedule();
        }

        function onScroll() {
            if (!reduced.matches) {
                schedule();
            }
        }

        function clearPointer() {
            pointerX = -1;
            pointerY = -1;
            schedule();
        }

        function show() {
            if (disposed || !original.naturalWidth) {
                return;
            }
            lastProgress = -1;
            drawType = engrave(original, artwork, compact.matches);
            draw();
            painted = true;
        }

        let blinkTimer: number;
        let reopenTimer: number;
        function hop() {
            if (!reduced.matches && scrollY === 0) {
                hopStart = performance.now();
                schedule();
            }
        }

        function wink() {
            if (reduced.matches || document.hidden || cover.getBoundingClientRect().bottom < 0) {
                return;
            }
            blink = true;
            schedule();
            clearTimeout(reopenTimer);
            reopenTimer = window.setTimeout(() => {
                blink = false;
                schedule();
            }, 115);
        }

        if (flight) {
            paintBooks(artwork.getContext('2d')!);
            draw();
            painted = true;
            blinkTimer = window.setTimeout(wink, 1450);
            cover.addEventListener('pointerdown', hop);
        } else {
            compact.addEventListener('change', show);
            if (original.complete) {
                show();
            } else {
                original.addEventListener('load', show, { once: true });
            }
        }

        cover.addEventListener('pointermove', point);
        cover.addEventListener('pointerleave', clearPointer);
        reduced.addEventListener('change', clearPointer);
        window.addEventListener('scroll', onScroll, { passive: true });
        window.addEventListener('resize', resize);
        document.addEventListener('visibilitychange', schedule);
        const observer = new ResizeObserver(resize);
        observer.observe(cover);
        observer.observe(playground);

        return () => {
            disposed = true;
            observer.disconnect();
            window.clearTimeout(blinkTimer);
            window.clearTimeout(reopenTimer);
            cancelAnimationFrame(frame);
            original.removeEventListener('load', show);
            compact.removeEventListener('change', show);
            cover.removeEventListener('pointerdown', hop);
            cover.removeEventListener('pointermove', point);
            cover.removeEventListener('pointerleave', clearPointer);
            reduced.removeEventListener('change', clearPointer);
            window.removeEventListener('scroll', onScroll);
            window.removeEventListener('resize', resize);
            document.removeEventListener('visibilitychange', schedule);
        };
    });
</script>

<div bind:this={cover} class={['cover', { painted, pixel: mode === 'flight' }]}>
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
    <img
        bind:this={original}
        src="/raven.webp"
        fetchpriority="high"
        width="920"
        height="775"
        alt={painted && mode === 'flight'
            ? 'A pixel raven perched on two books'
            : 'A raven perched above a rocky coastline'}
    />
    <canvas aria-hidden="true" bind:this={artwork} width="104" height="88"></canvas>
    <canvas aria-hidden="true" bind:this={bird} class="bird" width="104" height="88"></canvas>
</div>

<style>
    .cover {
        position: relative;
    }
    img {
        filter: url(#raven-ink);
        width: 100%;
        height: auto;
    }
    .painted.pixel img {
        opacity: 0;
    }
    canvas {
        position: absolute;
        inset: 0;
        width: 100%;
        height: 100%;
        pointer-events: none;
    }
    .pixel canvas {
        image-rendering: pixelated;
    }
    .bird {
        transform-origin: 43% 78.41%;
    }
</style>
