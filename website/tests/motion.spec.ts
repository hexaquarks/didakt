import { test, expect, button, rendered } from './fixtures';

test('the paper plane lands on the reader and follows the walkthrough', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/');
    await expect(page.locator('.cover')).toBeVisible();
    await expect(page.getByRole('group', { name: 'Motion preview' })).toHaveCount(0);
    await expect(rendered(page, 4)).toContainText('Figure 1');

    await button(page, 'Try the playground').click();
    await expect
        .poll(() =>
            page.evaluate(() => {
                const glider = document.querySelector('.glider')!.getBoundingClientRect();
                const terminal = document.querySelector('.terminal')!.getBoundingClientRect();
                const base = glider.top + glider.height * 0.8;
                return Math.abs(base - terminal.top);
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
    await page.goto('/?motion=raven');
    await expect(page.locator('.glider')).toBeVisible();
    await expect(rendered(page, 4)).toContainText('Figure 1');
    const reader = await page.locator('.terminal').elementHandle();

    await button(page, 'Original').press('Enter');
    await expect(page).toHaveURL(/motion=still/);
    await expect(page.locator('.raven img')).toHaveCSS('opacity', '1');
    await expect(page.locator('#walkthrough .rail')).toHaveCount(0);

    await button(page, 'Paper plane').click();
    await expect(button(page, 'Paper plane')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.locator('.glider')).toBeVisible();
    expect(await reader!.evaluate((node) => node.isConnected)).toBe(true);
});

test('reduced motion leaves the paper plane in place when scrolling', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/?motion=flight');
    const glider = page.locator('.glider');
    await expect(glider).toBeVisible();
    const position = await glider.evaluate((node) => getComputedStyle(node).transform);
    await button(page, 'Try the playground').click();
    await expect(page.locator('#playground h2')).toBeInViewport();
    await expect(glider).toHaveCSS('transform', position);
    await expect(rendered(page, 4)).toContainText('Figure 1');
});

test('the origami raven responds to tilt and respects a change to reduced motion', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/?motion=raven');
    await expect(button(page, 'Origami raven')).toHaveAttribute('aria-pressed', 'true');
    const glider = page.locator('.glider');
    await page.locator('.cover').hover({ position: { x: 25, y: 10 } });
    await expect
        .poll(() => glider.evaluate((node) => new DOMMatrix(getComputedStyle(node).transform).b))
        .not.toBe(0);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await expect(glider).toHaveCSS('transform', 'none');
    await expect(rendered(page, 4)).toContainText('Figure 1');
});

test('the last pointer position cannot override a scroll through the walkthrough', async ({
    page,
    hasTouch
}) => {
    await page.goto('/?motion=flight');
    const cover = page.locator('.cover');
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
