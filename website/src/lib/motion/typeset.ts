const alphabet = ' .:-=+*x%#@█';
const cellWidth = 10;
const cellHeight = 18;

// Sample the same engraving as the static cover. Black feathers stay dark and the
// unprinted paper stays empty, so the castle and the bird remain distinct.
export function engrave(image: HTMLImageElement, canvas: HTMLCanvasElement, compact: boolean) {
    const columns = compact ? 44 : 78;
    const rows = compact ? 20 : 36;
    const sampler = document.createElement('canvas');
    sampler.width = columns;
    sampler.height = rows;
    const source = sampler.getContext('2d')!;
    source.drawImage(image, 0, 0, columns, rows);
    const pixels = source.getImageData(0, 0, columns, rows).data;

    canvas.width = columns * cellWidth;
    canvas.height = rows * cellHeight;
    const ctx = canvas.getContext('2d')!;
    const glyphs: { x: number; y: number; ink: number; delay: number; tone: number }[] = [];

    for (let i = 0; i < columns * rows; i++) {
        const value = pixels[i * 4] / 255;
        if (value > 0.96) {
            continue;
        }
        const tone = Math.min(1, value * 1.45, (1 - value) * 3.4);
        const ink = Math.round(2 + tone * (alphabet.length - 3));
        const x = i % columns;
        const y = Math.floor(i / columns);
        const delay = Math.sin(x * 37.6 + y * 42.4) * 0.11 + (0.26 * y) / rows;
        glyphs.push({ x, y, ink, delay, tone });
    }

    return (scroll: number, pointerX: number, pointerY: number) => {
        ctx.clearRect(0, 0, canvas.width, canvas.height);
        ctx.font = 'bold 16px monospace';
        ctx.textBaseline = 'top';

        for (const { x, y, ink, delay, tone } of glyphs) {
            const dx = x / columns - pointerX;
            const dy = y / rows - pointerY;
            const distance = Math.sqrt(dx * dx + dy * dy);
            const highlight = Math.max(0, 1 - distance * 4);
            const fall = Math.max(0, scroll - delay - 0.11);
            if (fall >= 0.58) {
                continue;
            }

            const changing = fall > 0 || highlight > 0.15;
            const index = changing
                ? 1 + ((ink + Math.floor(fall * 32 + highlight * 9)) % (alphabet.length - 1))
                : ink;
            ctx.fillStyle = changing ? '#68e2fb' : '#bad7f5';
            ctx.globalAlpha = Math.min(1, 0.15 + tone * 0.9 + highlight) * (1 - fall / 0.58);
            ctx.fillText(alphabet[index], x * cellWidth, (y + fall * fall * 42) * cellHeight);
        }
    };
}
