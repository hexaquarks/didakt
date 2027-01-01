import { readFile } from 'node:fs/promises';
import { answerFor, questions } from '../src/lib/playground/answers';
import { publishedPapers as papers } from '../src/lib/playground/published';
import { test, expect, expectDownloadName, button, prefix, rendered, selectTool, start } from './fixtures';

test('read the PDF, change scale, follow a section and search actual page text', async ({ page }) => {
    await start(page);
    const reader = page.getByRole('region', { name: 'PDF reader' });
    const pdf = page.locator('.pdf-scroll');
    await expect(rendered(page, 4)).toContainText('Figure 1');
    const before = await pdf.evaluate((element) => element.scrollTop);

    await button(reader, 'Zoom in').click();
    await expect(button(reader, /^Fit width/)).toHaveText('110%');
    await expect.poll(() => pdf.evaluate((element) => element.scrollTop)).toBeGreaterThan(before);
    await button(reader, /^Fit width/).click();
    await expect(button(reader, /^Fit width/)).toHaveText('100%');

    await button(reader, 'Sections').click();
    await button(reader, /Discussion/).click();
    await expect(reader.locator('.count')).toHaveText('5/9');
    await expect(rendered(page, 5)).toContainText('Discussion');

    await button(reader, 'Find in PDF').click();
    const search = page.getByRole('textbox', { name: 'Find text in PDF' });
    await search.fill('nonexistentword');
    await expect(reader.getByRole('status')).toHaveText('0 matches');
    await expect(button(reader, 'Next match')).toBeDisabled();
    await search.fill('water');
    await expect(reader.getByRole('status')).toHaveText(/\d+ matches/);
    await search.press('Enter');
    await expect(page.locator('.main-pane')).toBeFocused();
    await expect(reader.locator('.count')).toHaveText('5/9');
    await expect(pdf.locator('.current-hit').first()).toBeInViewport();
    const counter = reader.getByRole('status');
    const first = Number((await counter.innerText()).split('/')[0]);
    await page.keyboard.press('n');
    await expect(counter).toHaveText(new RegExp('^' + (first + 1) + '/'));
    await page.keyboard.press('N');
    await expect(counter).toHaveText(new RegExp('^' + first + '/'));
    await page.keyboard.press('Escape');
    await expect(search).toBeHidden();
    await page.keyboard.press('l');
    await page.keyboard.press('h');
    await page.keyboard.press('j');
    await expect(page.locator('.main-pane')).toBeFocused();
});

test('Escape closes Find after a cancelled reset before leaving expanded view', async ({ page }) => {
    await start(page);
    await button(page, 'Expand playground').click();
    await button(page, 'Find in PDF').click();
    const search = page.getByRole('textbox', { name: 'Find text in PDF' });
    await search.fill('puzzle');
    const reset = button(page, 'Reset playground');
    await reset.press('Enter');
    await button(page.getByRole('dialog'), 'Cancel').press('Enter');

    await expect(reset).toBeFocused();
    await expect(search).toHaveValue('puzzle');
    await page.keyboard.press('Escape');
    await expect(search).toBeHidden();
    await expect(button(page, 'Exit expanded view')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(button(page, 'Exit expanded view')).toBeHidden();
});

test('find split phrases at high zoom and treat punctuation literally', async ({ page }) => {
    await start(page);
    const reader = page.getByRole('region', { name: 'PDF reader' });
    await button(reader, 'Zoom in').click();
    await button(reader, 'Zoom in').click();
    await button(reader, 'Find in PDF').click();

    const search = page.getByRole('textbox', { name: 'Find text in PDF' });
    const marks = rendered(page, 4).locator('mark.found');
    await search.fill('The    equivalent level');
    await expect(reader.getByRole('status')).toHaveText('1 match');
    await search.press('Enter');
    await expect(marks.first()).toBeInViewport();
    const fragments = await marks.allTextContents();
    expect(fragments.join(' ').replace(/\s+/g, ' ')).toBe('The equivalent level');

    await search.fill('.*[bad(');
    await expect(reader.getByRole('status')).toHaveText('0 matches');
    await expect(marks).toHaveCount(0);
    await search.fill('water');
    await expect(marks.first()).toHaveText(/^water$/i);
    await search.press('Escape');
    await expect(search).toHaveValue('The    equivalent level');
    await page.keyboard.press('Escape');
    await expect(marks).toHaveCount(0);
});

test('older PLOS pages load the local image decoder', async ({ page }) => {
    await start(page);
    const decoder = page.waitForResponse('**/decoders/jbig2.wasm');
    await page.locator('[data-tab="0009345"] .select-tab').click();
    await expect(rendered(page, 1)).toContainText('String Pulling');
    expect((await decoder).ok()).toBe(true);

    const fallback = await page.request.get('/decoders/jbig2_nowasm_fallback.js');
    expect(fallback.ok()).toBe(true);
    expect(await fallback.body()).toEqual(
        await readFile('node_modules/pdfjs-dist/wasm/jbig2_nowasm_fallback.js')
    );
});

test('a missing PDF offers its abstract without retrying the missing file', async ({ page }) => {
    await page.route('**/papers/0092895.pdf', (route) => route.fulfill({ status: 404 }), { times: 1 });
    await page.goto('/');
    await expect(page.getByRole('alert')).toHaveText('PDF unavailable.');
    await button(page, 'Try the playground').click();
    await expect(button(page, 'Retry')).toHaveCount(0);
    await page.keyboard.press('r');
    await page.keyboard.press('i');
    await expect(page.locator('.paper-details .summary')).toBeVisible();
    await page.keyboard.press('Escape');
    await button(page, 'Abstract').click();
    await expect(page.locator('.paper-details .summary')).toBeVisible();
    await page.keyboard.press('Escape');
    await button(page, 'Back').click();
    await expect(page.getByRole('region', { name: 'PDF reader' })).toBeHidden();
});

test('a failed PDF can be retried without losing the selected page', async ({ page }) => {
    await page.route('**/papers/0092895.pdf', (route) => route.abort(), { times: 1 });
    await page.goto('/');
    await expect(page.getByRole('alert')).toHaveText('Couldn’t display the PDF.');
    await button(page, 'Try the playground').click();
    await page.keyboard.press('j');
    await page.keyboard.press('/');
    await expect(page.getByRole('textbox', { name: 'Find text in PDF' })).toBeHidden();
    await button(page, 'Retry').click();
    await expect(rendered(page, 4)).toContainText('Figure 1');
    await expect(page.locator('.count')).toHaveText('4/9');
    await expect(page.getByRole('alert')).toBeHidden();
});

test('chat sources and page notes follow the paper through navigation', async ({ page }) => {
    await start(page);
    await selectTool(page, 'AI Chat');
    await button(page, 'What fooled the crows?').click();
    await expect(page.getByRole('log')).toContainText('48.9%');
    await button(page, 'Open [p. 5] in PDF').last().click();
    await expect(page.locator('.count')).toHaveText('5/9');

    await selectTool(page, 'Notes');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await notes.fill('Compare the two experiments.');
    await button(page, '+ p. 5').click();
    await expect(notes).toHaveValue(/p\. 5/);
    await notes.pressSequentially('Hidden connection');
    await prefix(page, ']');
    await selectTool(page, 'Notes');
    await expect(notes).toHaveValue(/^# Looking below the perch/);
    await expect(notes).not.toHaveValue(/Hidden connection/);

    await selectTool(page, 'AI Chat');
    const crow = page.getByRole('log').locator('.crow');
    await expect(crow).toBeVisible();
    await button(page, 'Summarize this paper.').click();
    await expect(crow).toHaveCount(0);
    await selectTool(page, 'Notes');
    await notes.fill('A different study');
    await prefix(page, '[');
    await selectTool(page, 'Notes');
    await expect(notes).toHaveValue(/Hidden connection/);
    await selectTool(page, 'AI Chat');
    const draft = page.getByRole('textbox', { name: 'Ask about this paper' });
    await draft.fill('What is the weather in Montréal?');
    await draft.press('Enter');
    await expect(page.getByRole('log')).toContainText('This demo has no answer');
    await button(page, 'Available questions').click();
    await button(page, 'Summarize this paper.').click();
    await expect(page.getByRole('log')).toContainText('In brief');
});

test('follow a citation and copy the selected study in native formats', async ({ page }) => {
    await start(page);
    await selectTool(page, 'Citations');
    await button(page, 'Cited by 1').click();
    await button(page, /Modifications to the Aesop/).click();
    await expect(page.locator('.paper-title')).toContainText('Modifications');
    await selectTool(page, 'Citations');
    await button(page, 'Cite').click();
    const dialog = page.getByRole('dialog');
    await expect(dialog.locator('strong')).toContainText('Modifications');
    await expect(dialog.locator('pre')).toContainText('Logan, C. J.');
    await dialog.locator('pre').selectText();
    await page.keyboard.press('Tab');
    await expect.poll(() => page.evaluate(() => window.getSelection()?.toString())).toBe('');
    await expect(dialog.locator('pre')).toContainText('@article');
    for (const format of ['Chicago author-date', 'IEEE', 'BibTeX']) {
        await button(dialog, format).click();
        await expect(dialog.locator('pre')).toContainText('10.1371/journal.pone.0103049');
    }
    const citation = await dialog.locator('pre').textContent();
    await button(dialog, 'Copy citation').click();
    await expect(page.locator('html')).toHaveAttribute('data-copied', citation!);
    await expect(page.locator('html')).toHaveAttribute('data-copied', /@article\{logan2014modifications/);
    await expect(dialog.locator('pre')).toContainText('PMC4108369');
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await button(page, /Using the Aesop/)
        .last()
        .click();
    await expect(page.locator('.paper-title')).toContainText('Water Displacement');
});

test('citation keys move focus and Enter opens the highlighted reference', async ({ page }) => {
    await start(page);
    await selectTool(page, 'Citations');
    await button(page, 'Cited by 1').click();
    await button(page, /Modifications to the Aesop/).click();
    await selectTool(page, 'Citations');

    const entries = page.locator('.related-paper');
    await expect(entries).toHaveCount(2);
    await entries.first().focus();
    await page.keyboard.press('j');
    await expect(entries.last()).toBeFocused();
    await page.keyboard.press('ArrowRight');
    await expect(button(page, 'Cited by 0')).toBeFocused();
    await page.keyboard.press('ArrowLeft');
    await expect(entries.first()).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await expect(page.locator('.paper-title')).toContainText('String');
});

test('hover spans the citation row without moving focus or selection', async ({ page, isMobile }) => {
    test.skip(isMobile, 'Mouse hover requires a pointer');

    await start(page);
    await selectTool(page, 'Citations');
    const citedBy = button(page, 'Cited by 1');
    await citedBy.click();

    const incoming = button(page, /Modifications to the Aesop/);
    await incoming.hover({ position: { x: 2, y: 2 } });
    await expect(incoming).toHaveCSS('background-color', 'rgb(27, 44, 64)');
    await expect(citedBy).toBeFocused();
    await expect(page.locator('.paper-title')).toContainText('Water Displacement');

    await incoming.click();
    await selectTool(page, 'Citations');
    const entries = page.locator('.related-paper');
    const selected = page.locator('.related[aria-current] .related-paper');
    const unselected = entries.last();
    const rowWidth = await unselected.locator('..').evaluate((row) => row.clientWidth);

    await entries.first().focus();
    await unselected.hover({ position: { x: rowWidth - 2, y: 2 } });
    await expect(unselected).toHaveCSS('background-color', 'rgb(53, 60, 74)');
    await expect(entries.first()).toBeFocused();
    await expect(selected).toHaveText(await entries.first().innerText());

    await button(page, 'References 2').hover();
    await expect(unselected).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
});

test('keyboard commands stay within the playground and respect edits', async ({ page }) => {
    await page.goto('/');
    await page.locator('header .brand').focus();
    await page.keyboard.press('l');
    await expect(page.locator('.count')).toHaveText('4/9');
    await button(page, 'Try the playground').click();

    await prefix(page, '2');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await expect(notes).toBeFocused();
    await notes.fill('a square y b // s?');
    await notes.press('End');
    await notes.pressSequentially(' Ctrl+x n');
    await expect(notes).toHaveValue('a square y b // s? Ctrl+x n');
    await expect(page.getByRole('dialog')).toBeHidden();
    await prefix(page, 'p');
    await page.keyboard.press('PageDown');
    await expect(page.locator('.count')).toHaveText('5/9');
    await prefix(page, 't');
    await prefix(page, 'r');
    await expect(page.getByRole('navigation', { name: 'Library tree' })).toBeVisible();
    await prefix(page, 's');
    await button(page, /Library tree Visible/).click();
    await page.keyboard.press('Escape');
    await expect(page.locator('.main-pane')).toBeVisible();
});

test('a pointer can finish or cancel a keyboard prefix before editing notes', async ({ page }) => {
    await start(page);
    await page.keyboard.press('Control+x');
    await button(page.locator('.terminal-status'), /Browse/).click();
    await expect(page.locator('[data-subject="bio"]')).toBeVisible();
    await page.keyboard.press('Escape');
    await page.keyboard.press('Control+x');
    await selectTool(page, 'Notes');

    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    await notes.fill('');
    await notes.press('n');
    await expect(notes).toHaveValue('n');
});

test('rotation, expansion and low zoom preserve the page through the end of a paper', async ({
    page,
    isMobile
}) => {
    await start(page);
    await page.setViewportSize({ width: 320, height: 568 });
    const position = page.locator('.count');
    const pdf = page.locator('.pdf-scroll');
    const expand = button(page, 'Expand playground');
    if (isMobile) {
        await expand.tap();
    } else {
        await expand.click();
    }

    await page.setViewportSize({ width: 568, height: 320 });
    await expect.poll(() => pdf.evaluate((element) => element.clientHeight)).toBeGreaterThan(100);
    await expect(rendered(page, 4)).toBeInViewport();

    await page.setViewportSize({ width: 390, height: 844 });
    await expect.poll(() => pdf.evaluate((element) => element.clientHeight)).toBeGreaterThan(420);
    await expect(position).toHaveText('4/9');
    await expect(button(page, 'Zoom out')).toBeDisabled();
    await button(page, 'Zoom in').click();
    await button(page, 'Zoom out').click();
    await expect(button(page, /^Fit width/)).toHaveText('100%');

    for (let number = 5; number <= 9; number++) {
        await button(page, 'Next page').click();
        await expect(position).toHaveText(number + '/9');
        await expect(rendered(page, number)).toBeInViewport();
    }

    await expect(button(page, 'Next page')).toBeDisabled();
    await button(page, 'Previous page').click();
    await expect(position).toHaveText('8/9');
    await button(page, 'Exit expanded view').click();
    await expect(position).toHaveText('8/9');
});

test('continuous PDF scrolling updates the page and notes use its new position', async ({
    page,
    isMobile
}) => {
    await start(page);
    const pdf = page.locator('.pdf-scroll');
    const sheet = rendered(page, 4);
    await expect(sheet).toBeInViewport();

    const distance = await sheet.evaluate((element) => element.clientHeight + 55);
    if (isMobile) {
        // Mobile WebKit has no wheel input. Exercise the same scroll event in the reader.
        await pdf.evaluate((element, pixels) => element.scrollBy(0, pixels), distance);
    } else {
        await pdf.hover();
        await page.mouse.wheel(0, distance);
    }
    await expect(page.locator('.count')).toHaveText('5/9');

    await selectTool(page, 'Notes');
    await button(page, '+ p. 5').click();
    await expect(page.getByRole('textbox', { name: 'Paper notes' })).toHaveValue(/p\. 5/);
});

test('each sample question and PDF page has an answer tied to a valid page', () => {
    for (const paper of papers) {
        for (const prompt of questions(paper)) {
            expect(answerFor(paper, prompt.question, 1)).toEqual(prompt);
            expect(prompt.page).toBeGreaterThan(0);
            expect(prompt.page).toBeLessThanOrEqual(paper.pages);
        }

        for (let page = 1; page <= paper.pages; page++) {
            const answer = answerFor(paper, 'Explain this page.', page);
            expect(answer?.page).toBe(page);
            expect(answer?.detail).toBeTruthy();
        }

        expect(answerFor(paper, 'Explain page 0', 1)).toBeUndefined();
        expect(answerFor(paper, 'Explain page 300', 1)).toBeUndefined();
        expect(answerFor(paper, 'Who funded this study?', 1)).toBeUndefined();
    }
});

test('page explanations preserve drafts and keyboard links return to the cited passage', async ({ page }) => {
    await start(page);
    await selectTool(page, 'AI Chat');
    const draft = page.getByRole('textbox', { name: 'Ask about this paper' });

    await draft.fill('A question for later');
    await prefix(page, 'e');
    await expect(page.getByRole('log')).toContainText('In panel F');
    await expect(draft).toHaveValue('A question for later');
    await prefix(page, 'f');
    await expect(button(page, 'Open [p. 4] in PDF').last()).toBeFocused();
    await page.keyboard.press('ArrowLeft');
    await expect(button(page, 'Open [p. 5] in PDF')).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.locator('.count')).toHaveText('5/9');

    await selectTool(page, 'AI Chat');
    await button(page, 'Explain p. 5').click();
    await expect(page.getByRole('log')).toContainText('48.9% correct');
    await expect(draft).toHaveValue('A question for later');
});

test('page links and a Markdown download reflect the latest note', async ({ page }) => {
    await start(page);
    await selectTool(page, 'Notes');
    const notes = page.getByRole('textbox', { name: 'Paper notes' });
    const body = 'p. 5 — Hidden connection\nCompare with p. 4. Ignore p. 22.';
    await notes.fill(body);
    const links = page.getByRole('group', { name: 'Pages in this note' });
    await expect(links.getByRole('button')).toHaveCount(2);

    const link = page.getByRole('link', { name: 'Export note as Markdown' });
    const download = page.waitForEvent('download');
    await prefix(page, 'e');
    const file = await download;
    await expectDownloadName(link, file, 'Water displacement.md');
    expect(await readFile(await file.path(), 'utf8')).toBe(body);
    await button(links, '[p. 5]').click();
    await expect(page.locator('.count')).toHaveText('5/9');
    await expect(rendered(page, 5)).toBeInViewport();
});

test('playground keys filter by action or sequence and recover from no matches', async ({ page }) => {
    await start(page);
    await prefix(page, '?');
    const search = page.getByRole('searchbox', { name: 'Search commands or shortcuts' });
    await expect(search).toBeFocused();
    await search.fill('toolbar');
    const dialog = page.getByRole('dialog');
    await expect(dialog.getByText('Focus the PDF toolbar')).toBeVisible();
    await search.fill('Ctrl+x 0');
    await expect(dialog.getByText('Show or hide reader sidebar')).toBeVisible();
    await search.fill('missing command');
    await expect(dialog.getByText('No matching shortcuts')).toBeVisible();
    await search.fill('ctrl+x browse');
    await expect(dialog.getByText('Ctrl+x n')).toBeVisible();
    await search.fill('ctrl-x browse');
    await expect(dialog.getByText('Ctrl+x n')).toBeVisible();
    await button(dialog, 'Close dialog').click();
    await expect(search).toBeHidden();
});

test('collapse the reader sidebar and reopen Notes from the keyboard', async ({ page, isMobile }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await start(page);
    const sidebar = page.locator('.side-pane');
    if (isMobile) {
        await button(page, 'Show sidebar').click();
        await expect(sidebar).toBeVisible();
    }

    await button(page, 'Hide sidebar').click();
    await expect(sidebar).toBeHidden();
    await expect(rendered(page, 4)).toContainText('Figure 1');

    await prefix(page, '2');
    await expect(sidebar).toBeVisible();
    await expect(sidebar.locator('textarea')).toBeFocused();

    const opener = button(page, 'Open reader sidebar');
    await expect(opener).toBeHidden();
    await prefix(page, '0');
    await expect(sidebar).toBeHidden();
    await opener.click();
    await expect(opener).toBeHidden();
    await expect(sidebar.locator('textarea')).toBeFocused();

    await button(page, 'Hide sidebar').click();
    await button(page, 'Show sidebar').click();
    await expect(sidebar.locator('textarea')).toBeFocused();
});

test('a default tool is used on reopen while explicit shortcuts select their own tool', async ({ page }) => {
    await start(page);
    await prefix(page, 's');
    await button(page, 'Default tab Last used').click();
    await button(page, 'Default tab AI Chat').click();
    await expect(button(page, 'Default tab Notes')).toBeVisible();
    await page.keyboard.press('Escape');

    await prefix(page, '3');
    await expect(page.getByRole('group', { name: 'Citation direction' })).toBeVisible();
    await button(page, 'Hide sidebar').click();
    await button(page, 'Open reader sidebar').click();
    await expect(page.locator('.side-pane textarea')).toBeFocused();
});

test('Last used carries Notes into a new paper and keeps the original tab intact', async ({
    page,
    isMobile
}) => {
    await start(page);
    await selectTool(page, 'Notes');
    await button(page, 'Browse papers').click();
    const filter = page.getByRole('textbox', { name: 'Filter subjects' });
    await filter.fill('cs.LG');
    await filter.press('Enter');
    await page.keyboard.press('Enter');
    await page.locator('.open-paper:visible').first().press('Enter');
    await expect(rendered(page, 1)).toBeAttached();
    if (isMobile) {
        await button(page, 'Show sidebar').click();
    }

    const editor = page.locator('.side-pane textarea');
    await expect(editor).toBeVisible();
    await selectTool(page, 'AI Chat');
    await button(page, /Using the Aesop/)
        .first()
        .click();
    if (isMobile) {
        await button(page, 'Show sidebar').click();
    }
    await expect(editor).toBeVisible();
});
