import type { Page } from '@playwright/test';
import { test, expect, button, prefix, rendered, start } from './fixtures';

function caption(page: Page) {
    return rendered(page, 4).locator('.pdf-text span').filter({ hasText: 'Figure 1. Diagrams' }).first();
}

async function selectCaption(page: Page, mobile: boolean) {
    const text = caption(page);
    await text.scrollIntoViewIfNeeded();

    if (mobile) {
        // WebKit's platform selection handles are outside Playwright's page surface.
        await page.locator('.pdf-scroll').focus();
        await text.evaluate((element) => {
            const selection = document.getSelection()!;
            const range = document.createRange();
            range.selectNodeContents(element);
            selection.removeAllRanges();
            selection.addRange(range);
        });
    } else {
        const box = (await text.boundingBox())!;
        const middle = box.y + box.height / 2;
        await page.mouse.move(box.x + 1, middle);
        await page.mouse.down();
        await page.mouse.move(box.x + box.width - 1, middle, { steps: 6 });
        await page.mouse.up();
    }

    await expect(button(page, 'Add to notes')).toBeVisible();
}

test('highlights follow the passage through zoom, tab switches and removal', async ({ page, isMobile }) => {
    await start(page);
    await selectCaption(page, isMobile);
    await page.keyboard.press('c');
    const green = button(page, 'Highlight in Green');
    await expect(green).toBeVisible();
    await green.click();

    const mark = rendered(page, 4).locator('.highlight');
    await expect(mark).toHaveCSS('background-color', 'rgb(119, 232, 146)');
    const original = (await mark.boundingBox())!;
    await button(page, 'Zoom in').click();
    await expect.poll(async () => (await mark.boundingBox())?.width).toBeGreaterThan(original.width);
    await prefix(page, ']');
    await expect(page.locator('.highlight')).toHaveCount(0);
    await prefix(page, '[');

    await expect(mark).toBeVisible();
    const text = (await caption(page).boundingBox())!;
    const restored = (await mark.boundingBox())!;
    expect(Math.abs(text.x - restored.x)).toBeLessThan(3);
    expect(Math.abs(text.y - restored.y)).toBeLessThan(3);
    await selectCaption(page, isMobile);
    await page.keyboard.press('u');
    await expect(mark).toHaveCount(0);
});

test('Annotations returns to the highlighted passage and follows removals', async ({ page, isMobile }) => {
    await start(page);
    await selectCaption(page, isMobile);
    await page.keyboard.press('h');
    await expect(rendered(page, 4).locator('.highlight')).toBeVisible();
    await button(page, 'Next page').click();
    await page.keyboard.press('Shift+A');

    const panel = page.getByRole('complementary', { name: 'Paper navigation' });
    await button(panel, /Figure 1. Diagrams/).click();
    await expect(page.locator('.count')).toHaveText('4/9');
    await expect(rendered(page, 4).locator('.highlight')).toBeInViewport();
    if (!isMobile) {
        await button(panel, 'Close paper navigation').click();
    }
    await selectCaption(page, isMobile);
    await page.keyboard.press('u');
    await page.keyboard.press('Shift+A');
    await expect(panel.getByRole('status')).toHaveText('No annotations');
});

test('adding a passage saves a note with the original page number', async ({ page, isMobile }) => {
    await start(page);
    await button(page, 'Find in PDF').click();
    await page.getByRole('textbox', { name: 'Find text in PDF' }).fill('Figure 1.');
    await expect(caption(page).locator('mark.found')).toHaveText('Figure 1.');
    await selectCaption(page, isMobile);

    if (isMobile) {
        await button(page, 'Add to notes').tap();
    } else {
        await button(page, 'Add to notes').click();
    }

    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await expect(notes).toBeFocused();
    await expect(notes).toHaveValue(/p\. 4 — “Figure 1\. Diagrams of the apparatus/);
    await prefix(page, 'p');
    await expect(button(page, 'Add to notes')).toBeHidden();
    await page.keyboard.press('h');
    await expect(page.locator('.count')).toHaveText('3/9');
});

test('quoting opens Notes and returns to the source page', async ({ page, isMobile }) => {
    await start(page);
    await selectCaption(page, isMobile);
    const quote = button(page, 'Quote with source');
    if (isMobile) {
        await quote.tap();
    } else {
        await quote.click();
    }

    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await expect(notes).toBeFocused();
    await expect(notes).toHaveValue(
        /> Figure 1\. Diagrams[\s\S]*Jelbert et al\. \(2014\), PMC3966847, PDF p\. 4/
    );
    const draft = 'Earlier observation.\n'.repeat(80);
    await notes.fill(draft);
    await prefix(page, 'p');
    await selectCaption(page, isMobile);
    await page.keyboard.press('Shift+T');
    await expect(notes).toBeFocused();
    expect((await notes.inputValue()).startsWith(draft + '\n\n> Figure 1')).toBe(true);

    const endVisible = () =>
        notes.evaluate(
            (field: HTMLTextAreaElement) => field.scrollTop + field.clientHeight >= field.scrollHeight - 1
        );
    await expect.poll(endVisible).toBe(true);
    await button(page, '[p. 4]').click();
    await expect(page.locator('.count')).toHaveText('4/9');
});

async function enlargePage(page: Page, control: string) {
    const original = (await caption(page).boundingBox())!;
    await button(page, control).click();
    // PDF.js swaps in a new text layer after repainting the resized page.
    await expect.poll(async () => (await caption(page).boundingBox())?.width).toBeGreaterThan(original.width);
}

async function selectWords(page: Page, from: number, to: number) {
    await caption(page).scrollIntoViewIfNeeded();
    await page.locator('.pdf-scroll').focus();
    await caption(page).evaluate(
        (span, [start, end]) => {
            const range = document.createRange();
            range.setStart(span.firstChild!, start);
            range.setEnd(span.firstChild!, end);

            const selection = document.getSelection()!;
            selection.removeAllRanges();
            selection.addRange(range);
        },
        [from, to]
    );
    await expect(button(page, 'Add to notes')).toBeVisible();
}

test('overlapping highlights can be recolored or removed one at a time', async ({ page }) => {
    await start(page);
    const marks = rendered(page, 4).locator('.highlight');
    await selectWords(page, 0, 18);
    await page.keyboard.press('h');
    await expect(marks).toHaveCount(1);

    await selectWords(page, 10, 18);
    await page.keyboard.press('h');
    await expect(marks).toHaveCount(2);

    await enlargePage(page, 'Zoom in');
    await selectWords(page, 0, 18);
    await page.keyboard.press('c');
    await page.keyboard.press('2');
    await expect(marks).toHaveCount(2);
    await expect(marks.last()).toHaveCSS('background-color', 'rgb(119, 232, 146)');

    // An exact match wins over a newer, overlapping mark.
    await selectWords(page, 10, 18);
    await page.keyboard.press('u');
    await expect(marks).toHaveCount(1);
    await expect(marks).toHaveCSS('background-color', 'rgb(119, 232, 146)');

    await selectWords(page, 10, 18);
    await page.keyboard.press('c');
    await page.keyboard.press('4');
    await expect(marks).toHaveCount(2);
    await selectWords(page, 0, 20);
    await page.keyboard.press('u');
    await expect(marks).toHaveCount(1);
    await expect(marks).toHaveCSS('background-color', 'rgb(119, 232, 146)');
});

test('underlines share the highlight color and keep their own mark', async ({ page, isMobile }) => {
    await start(page);
    const highlights = rendered(page, 4).locator('.highlight');
    const underlines = rendered(page, 4).locator('.underline');
    await selectWords(page, 0, 18);
    await page.keyboard.press('c');
    await page.keyboard.press('2');
    await expect(highlights).toHaveCount(1);

    // A key term inside a highlighted passage keeps both marks.
    await selectWords(page, 10, 18);
    await page.keyboard.press('Shift+U');
    await expect(underlines).toHaveCount(1);
    await expect(highlights).toHaveCount(1);
    await expect(underlines).toHaveCSS('background-color', 'rgb(24, 138, 62)');

    const passage = (await highlights.boundingBox())!;
    const line = (await underlines.boundingBox())!;
    expect(line.height).toBeLessThan(passage.height / 2);
    expect(Math.abs(line.y + line.height - passage.y - passage.height)).toBeLessThan(1);

    await page.keyboard.press('Shift+A');
    const panel = page.getByRole('complementary', { name: 'Paper navigation' });
    await expect(panel.locator('.mark')).toHaveCount(2);
    await expect(panel.locator('.mark.underlined')).toHaveCount(1);
    await button(panel, 'Close paper navigation').click();

    // Marking the exact passage again changes its style.
    await selectWords(page, 10, 18);
    await page.keyboard.press('h');
    await expect(underlines).toHaveCount(0);
    await expect(highlights).toHaveCount(2);

    await selectWords(page, 10, 18);
    const underline = button(page, 'Underline');
    if (isMobile) {
        await underline.tap();
    } else {
        await underline.click();
    }
    await expect(underlines).toHaveCount(1);
    await expect(highlights).toHaveCount(1);

    await selectWords(page, 10, 18);
    await page.keyboard.press('u');
    await expect(underlines).toHaveCount(0);
    await expect(highlights).toHaveCount(1);
});

test('Escape from Reset still unwinds the active tools in expanded view', async ({ page, browserName }) => {
    await start(page);
    await enlargePage(page, 'Expand playground');
    await selectWords(page, 0, 18);
    await page.keyboard.press('c');
    const purple = button(page, 'Highlight in Purple');
    await expect(purple).toBeVisible();
    const reset = button(page, 'Reset playground');
    await reset.press('Enter');
    await expect(page.getByRole('dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(reset).toBeFocused();

    if (browserName === 'webkit') {
        // Moving focus into the dialog collapses WebKit’s native text range.
        expect(await page.evaluate(() => document.getSelection()?.isCollapsed)).toBe(true);
        await expect(purple).toBeHidden();
    } else {
        await expect(purple).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(purple).toBeHidden();
        await expect(button(page, 'Add to notes')).toBeVisible();
        await page.keyboard.press('Escape');
    }

    await expect(button(page, 'Add to notes')).toBeHidden();
    await expect(button(page, 'Exit expanded view')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(button(page, 'Exit expanded view')).toBeHidden();
});

test('Escape dismisses the palette and selection before leaving expanded view', async ({ page }) => {
    await start(page);
    await enlargePage(page, 'Expand playground');
    await selectWords(page, 0, 18);
    await page.keyboard.press('c');
    const purple = button(page, 'Highlight in Purple');
    const expanded = button(page, 'Exit expanded view');
    await expect(purple).toBeVisible();

    await page.keyboard.press('Escape');
    await expect(purple).toBeHidden();
    await expect(button(page, 'Add to notes')).toBeVisible();
    await expect(expanded).toBeVisible();

    await page.keyboard.press('Escape');
    await expect(button(page, 'Add to notes')).toBeHidden();
    await expect(expanded).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(expanded).toBeHidden();
});
