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
