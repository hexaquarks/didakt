import { test, expect, button, prefix, rendered, selectTool, start } from './fixtures';

test('Sections opens beside the article, folds branches and jumps to a two-column heading', async ({
    page,
    isMobile
}) => {
    await start(page);
    const pdf = page.locator('.pdf-scroll');
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    const original = (await pdf.boundingBox())!;

    await button(page, 'Sections').click();
    await expect(drawer).toBeVisible();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(button(drawer, /The six experiments/)).toHaveAttribute('aria-current', 'location');
    const opened = (await pdf.boundingBox())!;
    expect(Math.abs(original.x - opened.x)).toBeLessThan(1);
    expect(Math.abs(original.width - opened.width)).toBeLessThan(1);

    await button(drawer, 'Collapse Methods').click();
    await expect(button(drawer, /Initial training/)).toHaveCount(0);
    await page.keyboard.press('ArrowRight');
    await expect(button(drawer, /Initial training/)).toBeVisible();
    await page.keyboard.press('l');
    await expect(button(drawer, /Ethics statement/)).toBeFocused();
    await page.keyboard.press('h');
    await expect(drawer.locator('.jump').filter({ hasText: 'Methods' })).toBeFocused();

    await button(drawer, /Discussion/).click();
    await expect(rendered(page, 5)).toBeAttached();
    await expect(drawer).toHaveCount(isMobile ? 0 : 1);
    const title = rendered(page, 5).getByText('Discussion', { exact: true }).first();
    await expect(title).toBeInViewport();
    expect(Math.abs((await title.boundingBox())!.y - (await pdf.boundingBox())!.y)).toBeLessThan(22);
    await page.keyboard.press('b');
    await expect(page.locator('.count')).toHaveText('4/9');
    await page.keyboard.press('f');
    await expect(page.locator('.count')).toHaveText('5/9');
    if (!isMobile) {
        await button(page, 'Jump back').click();
        await expect(page.locator('.count')).toHaveText('4/9');
        await button(page, 'Jump forward').click();
        await expect(page.locator('.count')).toHaveText('5/9');
        await button(drawer, 'Close paper navigation').click();
        await expect(button(page, 'Go to page 5')).toHaveAttribute('aria-current', 'page');
    }
});

test('note and chat page links reveal the paper when Sections covers it', async ({ page, isMobile }) => {
    await page.goto('/?demo=sections#playground');
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    await expect(drawer).toBeVisible();

    await selectTool(page, 'Notes');
    await page.getByRole('textbox', { name: 'Paper notes' }).fill('Recheck p. 8');
    await button(page, '[p. 8]').click();
    await expect(page.locator('.count')).toHaveText('8/9');
    await expect(drawer).toHaveCount(isMobile ? 0 : 1);
    await expect(rendered(page, 8)).toBeInViewport();

    if (isMobile) {
        await button(page, 'Sections').click();
    }
    await selectTool(page, 'AI Chat');
    await button(page, 'Open [p. 5] in PDF').first().click();
    await expect(page.locator('.count')).toHaveText('5/9');
    await expect(drawer).toHaveCount(isMobile ? 0 : 1);
    await expect(rendered(page, 5)).toBeInViewport();
});

test('the section filter handles no matches, Escape, pane changes and a zoomed target', async ({ page }) => {
    await start(page);
    for (let i = 0; i < 4; i++) {
        await button(page, 'Zoom in').click();
    }
    await page.keyboard.press('t');
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    const filter = drawer.getByRole('textbox', { name: 'Filter sections' });
    await page.keyboard.press('/');
    await expect(filter).toBeFocused();
    await filter.fill('dolphin');
    await expect(drawer.getByRole('status')).toHaveText('No matching sections');
    await filter.press('Enter');
    await expect(page.locator('.count')).toHaveText('4/9');
    await filter.press('Escape');
    await expect(filter).toHaveValue('');
    await expect(button(drawer, /The six experiments/)).toBeFocused();

    await filter.fill('U-tube');
    await expect(drawer.locator('.jump')).toHaveCount(1);
    await prefix(page, 'r');
    await expect(drawer).toBeHidden();
    await prefix(page, 'p');
    await expect(filter).toHaveValue('U-tube');
    await button(drawer, /U-tube/).press('Enter');
    await expect(page.locator('.count')).toHaveText('5/9');
    await expect
        .poll(() =>
            page
                .locator('.pdf-scroll')
                .evaluate((el) => el.scrollLeft / Math.max(1, el.scrollWidth - el.clientWidth))
        )
        .toBeGreaterThan(0.9);
    await expect(rendered(page, 5)).toBeAttached();
    await page.keyboard.press('b');
    await expect(page.locator('.count')).toHaveText('4/9');
    await expect.poll(() => page.locator('.pdf-scroll').evaluate((el) => el.scrollLeft)).toBe(0);
});

test('the toolbar skips unavailable buttons and leaves the document reachable by keyboard', async ({
    page
}) => {
    await start(page);
    await page.keyboard.press('Enter');
    await expect(button(page, 'Sections')).toBeFocused();
    await page.keyboard.press('ArrowRight');
    await expect(button(page, 'Previous page')).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(page.locator('.main-pane')).toBeFocused();
    await page.keyboard.press('i');
    await expect(page.getByRole('dialog')).toContainText('PLOS ONE');
    await page.keyboard.press('Escape');
    await page.keyboard.press('t');
    const drawer = page.getByRole('complementary', { name: 'Paper navigation' });
    await expect(drawer).toBeVisible();
    await page.keyboard.press('Shift+A');
    await expect(drawer.getByRole('status')).toHaveText('No annotations');
    await page.keyboard.press('Escape');
    await expect(drawer).toBeHidden();
    await expect(page.locator('.count')).toHaveText('4/9');
});

test('the reader fills the sidebar space with Sections open', async ({ page, isMobile }) => {
    await start(page);
    if (isMobile) {
        await button(page, 'Show sidebar').click();
        await button(page, 'Hide sidebar').click();
        await button(page, 'Sections').click();
    } else {
        await button(page, 'Sections').click();
        await button(page, 'Hide sidebar').click();
    }

    const rightEdge = (selector: string) =>
        page.locator(selector).evaluate((element) => element.getBoundingClientRect().right);
    const edge = await rightEdge('.terminal-workspace');
    expect(await rightEdge('.main-pane')).toBeCloseTo(edge, 0);

    await button(page, 'Show sidebar').click();
    await expect(page.locator('.side-pane')).toBeVisible();
    if (!isMobile) {
        expect(await rightEdge('.main-pane')).toBeLessThan(edge);
    }
});
