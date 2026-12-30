import { test as base, expect, type Download, type Locator, type Page } from '@playwright/test';

export const test = base.extend({
    page: async ({ page, baseURL }, use) => {
        const errors: string[] = [];
        page.on('pageerror', (error) => errors.push(error.message));
        page.on('console', (message) => {
            // Missing PDF image codecs otherwise leave holes in an apparently rendered page.
            if (/Warning:.*(JBig2|WasmInstance|XObject)/i.test(message.text())) {
                errors.push(message.text());
            }
        });

        await page.route('**/*', async (route) => {
            const url = new URL(route.request().url());
            if (url.origin === baseURL || ['data:', 'blob:'].includes(url.protocol)) {
                await route.continue();
                return;
            }

            errors.push('Unexpected request to ' + url.origin);
            await route.abort();
        });

        // Never touch the machine clipboard, including when a copy action succeeds.
        await page.addInitScript(() => {
            Object.defineProperty(navigator, 'clipboard', {
                configurable: true,
                value: {
                    async writeText(value: string) {
                        document.documentElement.dataset.copied = value;
                    }
                }
            });
        });

        await use(page);
        expect(errors).toEqual([]);
    }
});

export { expect };

export async function expectDownloadName(link: Locator, file: Download, name: string) {
    await expect(link).toHaveAttribute('download', name);

    // Linux WebKit replaces spaces when suggesting a filename for a data URL.
    const linuxWebKit = process.platform === 'linux' && test.info().project.use.browserName === 'webkit';
    expect(file.suggestedFilename()).toBe(linuxWebKit ? name.replaceAll(' ', '_') : name);
}

export function button(root: Page | Locator, name: string | RegExp) {
    return root.getByRole('button', { name, exact: typeof name === 'string' });
}

export async function start(page: Page) {
    await page.goto('/');
    await expect(page.locator('.pdf-scroll [data-page="4"] canvas')).toBeAttached();
    await button(page, 'Try the playground').click();
}

export async function openTree(page: Page) {
    const tree = page.getByRole('navigation', { name: 'Library tree' });
    if (!(await tree.isVisible())) {
        await button(page, 'Library').click();
    }
    return tree;
}

export async function selectTool(page: Page, tool: 'AI Chat' | 'Notes' | 'Citations') {
    const mobile = page.getByRole('group', { name: 'Playground panes' });
    const tabs = (await mobile.isVisible()) ? mobile : page.getByRole('group', { name: 'Reading tools' });
    await button(tabs, tool).click();
}

export async function prefix(page: Page, key: string) {
    await page.keyboard.press('Control+x');
    await page.keyboard.press(key);
}

export function rendered(page: Page, number: number) {
    return page.locator('.pdf-scroll [data-page="' + number + '"][data-rendered="true"]');
}

export async function selectOnlyProvider(dialog: Locator, name: string) {
    await button(dialog, 'Custom').click();
    await button(dialog, name).click();
    await button(dialog, 'OpenAlex').click();
}
