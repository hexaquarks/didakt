import { test, expect, button, rendered } from './fixtures';

test('the raven lands on the reader and follows the walkthrough', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/');
    await expect(page.locator('.cover.painted')).toBeVisible();
    await expect(page.getByRole('group', { name: 'Motion preview' })).toHaveCount(0);
    await expect(rendered(page, 4)).toContainText('Figure 1');

    await button(page, 'Try the playground').click();
    await expect
        .poll(() =>
            page.evaluate(() => {
                const bird = document.querySelector('.bird')!.getBoundingClientRect();
                const terminal = document.querySelector('.terminal')!.getBoundingClientRect();
                const feet = bird.top + (bird.height * 69) / 88;
                return Math.abs(feet - terminal.top);
            })
        )
        .toBeLessThan(2);
    await expect(page.locator('.terminal')).toBeInViewport();

    await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
    const step = page.locator('#walkthrough article.current h3');
    await expect(step).toHaveText('Compare the results');
    await button(page, 'Find Jelbert’s papers').focus();
    await expect(step).toHaveText('Find a study');
    if (test.info().project.use.hasTouch) {
        await button(page, 'Explore citations').focus();
    } else {
        await page.keyboard.press('Tab');
    }
    await expect(step).toHaveText('Follow a citation');
});

test('switching covers keeps the same reader and offers the original artwork', async ({ page }) => {
    await page.goto('/?motion=type');
    await expect(page.locator('.cover.painted:not(.pixel)')).toBeVisible();
    await expect(rendered(page, 4)).toContainText('Figure 1');
    const reader = await page.locator('.terminal').elementHandle();

    await button(page, 'Original').press('Enter');
    await expect(page).toHaveURL(/motion=still/);
    await expect(page.locator('.raven img')).toHaveCSS('opacity', '1');
    await expect(page.locator('#walkthrough .rail')).toHaveCount(0);

    await button(page, 'Flight').click();
    await expect(button(page, 'Flight')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('.cover.painted.pixel')).toBeVisible();
    expect(await reader!.evaluate((node) => node.isConnected)).toBe(true);
});

test('reduced motion leaves the raven on the books when scrolling', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/?motion=flight');
    const bird = page.locator('.painted .bird');
    await expect(bird).toBeVisible();
    const position = await bird.evaluate((node) => getComputedStyle(node).transform);
    await button(page, 'Try the playground').click();
    await expect(page.locator('#playground h2')).toBeInViewport();
    await expect(bird).toHaveCSS('transform', position);
    await expect(rendered(page, 4)).toContainText('Figure 1');
});

test('Typeset responds to the pointer until reduced motion is enabled', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/?motion=type');
    const art = page.locator('.cover.painted:not(.pixel) canvas').first();
    await expect(art).toBeVisible();

    const highlights = () =>
        art.evaluate((canvas: HTMLCanvasElement) => {
            const ctx = canvas.getContext('2d')!;
            const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
            for (let i = 0; i < pixels.length; i += 4) {
                if (pixels[i + 3] > 128 && pixels[i + 1] - pixels[i] > 80) {
                    return true;
                }
            }
            return false;
        });

    await page.locator('.cover').hover();
    await expect.poll(highlights).toBe(true);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await expect.poll(highlights).toBe(false);
    await expect(rendered(page, 4)).toContainText('Figure 1');
});

test('the last pointer position cannot override a scroll through the walkthrough', async ({
    page,
    hasTouch
}) => {
    await page.goto('/?motion=flight');
    const cover = page.locator('.cover.painted');
    if (hasTouch) {
        await cover.tap();
    } else {
        await cover.click();
    }

    const headings = page.locator('#walkthrough article h3');
    const current = page.locator('#walkthrough article.current h3');
    for (const index of [0, 1, 0]) {
        const heading = headings.nth(index);
        await heading.evaluate((element) => element.scrollIntoView({ block: 'center' }));
        await expect(current).toHaveText(await heading.innerText());
    }
    await expect(rendered(page, 4)).toContainText('Figure 1');
});
