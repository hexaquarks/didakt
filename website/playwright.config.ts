import { defineConfig } from '@playwright/test';

const baseURL = 'http://127.0.0.1:4183';

export default defineConfig({
    testDir: './tests',
    testMatch: '**/*.spec.ts',
    workers: 2,
    retries: 0,
    failOnFlakyTests: true,
    use: {
        baseURL,
        headless: true,
        reducedMotion: 'reduce',
        actionTimeout: 5500,
        screenshot: 'only-on-failure'
    },
    projects: [
        {
            name: 'desktop',
            use: { browserName: 'chromium', viewport: { width: 1440, height: 1010 } }
        },
        {
            name: 'phone',
            use: {
                browserName: 'webkit',
                viewport: { width: 390, height: 844 },
                isMobile: true,
                hasTouch: true,
                deviceScaleFactor: 2
            }
        }
    ],
    webServer: {
        command: 'npm run build && npm run preview -- --port 4183 --strictPort',
        url: baseURL,
        reuseExistingServer: false
    }
});
