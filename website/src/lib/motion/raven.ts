// Pixel coordinates stay fixed across the cover illustration and the small perching bird.
type Brush = CanvasRenderingContext2D;
const outline = '#080e21';
const shadow = '#151c3a';
const indigo = '#27335b';
const blue = '#42548b';
const sky = '#7197cd';
const frost = '#b5dfff';
const cyan = '#68e2fb';

function shape(ctx: Brush, color: string, path: string) {
    ctx.fillStyle = color;
    ctx.fill(new Path2D(path));
}

function head(ctx: Brush, blink: boolean, look: number) {
    ctx.save();
    ctx.translate(40, 32);
    ctx.rotate(look);
    ctx.translate(-40, -32);

    shape(
        ctx,
        sky,
        'M18 27L24 20 27 14 34 10 44 9 51 11 58 10 54 14 60 15 55 17 59 21 55 21 56 32 46 41 26 37Z'
    );
    shape(ctx, indigo, 'M19 28L26 19 30 15 36 12 45 11 53 14 50 15 56 17 52 18 55 23 54 32 45 42 24 35Z');
    shape(ctx, blue, 'M23 24L30 15 39 11 49 12 40 14 34 18 46 15 38 19 31 20Z');
    shape(ctx, frost, 'M24 21L29 14 36 10 46 10 36 12 30 16Z');
    shape(
        ctx,
        shadow,
        'M19 27L28 20 37 19 46 21 42 23 51 23 44 26 50 27 42 30 36 38 34 44 31 40 27 44 26 38 22 39Z'
    );
    shape(ctx, outline, 'M19 28L31 21 40 21 44 24 38 30 26 32 23 35 12 34 6 36 8 31Z');
    shape(ctx, blue, 'M6 36L8 30 14 26 24 24 29 29 21 30 12 31Z');
    shape(ctx, frost, 'M7 32L13 26 24 24 22 26 14 28Z');
    shape(ctx, indigo, 'M11 33L27 31 22 34Z');

    if (blink) {
        ctx.fillStyle = cyan;
        ctx.fillRect(31, 25, 7, 1);
    } else {
        shape(ctx, cyan, 'M31 23H38V28H36V29H32V28H31Z');
        ctx.fillStyle = outline;
        ctx.fillRect(32, 24, 4, 4);
        ctx.fillStyle = '#fff';
        ctx.fillRect(32, 23, 2, 2);
    }
    shape(ctx, blue, 'M44 30L50 27 46 32 41 34ZM39 32L36 39 36 35ZM50 22L47 20 48 18Z');
    ctx.restore();
}

function foldedWing(ctx: Brush) {
    shape(ctx, outline, 'M40 40L47 31 59 29 69 36 79 50 91 59 83 60 89 64 77 63 80 67 62 62 44 51Z');
    shape(ctx, blue, 'M40 41L46 33 53 30 62 32 71 40 84 56 75 54 80 60 70 58 73 62 46 51Z');
    shape(ctx, indigo, 'M43 41L49 34 60 33 69 40 79 53 60 43 76 57 52 46 68 59 45 50Z');
    shape(ctx, sky, 'M40 42L44 34 51 30 60 30 68 36 57 33 49 35ZM62 37L71 42 76 49Z');
    shape(ctx, shadow, 'M41 44L48 37 57 35 63 39 57 39 69 47 59 44 65 49 54 45 58 50 49 45 50 49Z');
    shape(ctx, blue, 'M45 42L51 36 57 36 49 40ZM51 42L55 39 59 41ZM59 51L69 55 72 58Z');
}

function openWing(ctx: Brush, beat: number) {
    ctx.save();
    ctx.translate(51, 37);
    ctx.rotate(0.27 + beat * 0.86);
    ctx.scale(0.79, 0.84);
    shape(ctx, blue, 'M-9 1L2 -13 17 -18 46 -16 33 -10 48 -10 34 -4 45 -3 30 1 39 4 21 6 26 9 7 11Z');
    shape(ctx, indigo, 'M-6 0L3 -10 18 -15 39 -15 15 -9 38 -9 17 -4 35 -2 14 1 30 4 10 7Z');
    shape(ctx, sky, 'M-9 1L2 -13 17 -18 45 -16 16 -15 4 -10Z');
    shape(ctx, shadow, 'M-7 1L7 -9 20 -10 14 -6 23 -6 14 -2 18 0 9 2 12 5 4 6Z');
    ctx.restore();
}

export function paintBird(ctx: Brush, flight: number, beat: number, look: number, blink: boolean) {
    ctx.clearRect(0, 0, 104, 88);
    ctx.save();
    ctx.translate(46, 41);
    ctx.rotate(-0.26 * flight);
    ctx.translate(-46, -41);

    if (flight > 0.32) {
        openWing(ctx, beat * 0.7 - 0.32);
    }
    shape(ctx, blue, 'M48 45L68 47 98 70 91 70 94 74 81 73 61 63Z');
    shape(ctx, shadow, 'M53 51L69 51 92 68 78 63 88 71 69 65Z');
    if (flight < 0.48) {
        shape(ctx, sky, 'M37 56H41L40 67H43V69H31L34 67H37ZM51 57H55L52 67H56V69H43L46 67H49Z');
        shape(ctx, indigo, 'M37 57H41L40 65H37ZM51 59H54L52 65H49Z');
    }
    shape(ctx, sky, 'M25 28L49 20 63 32 69 54 59 61 43 62 32 57 25 51 22 43Z');
    shape(ctx, indigo, 'M26 28L49 22 63 32 69 54 59 61 45 63 32 56 26 49 24 41Z');
    shape(ctx, shadow, 'M29 38L48 27 54 45 69 54 55 61 42 60 33 54 37 54 31 48 35 50Z');
    shape(ctx, blue, 'M24 41L27 49 34 54 29 48ZM27 40L30 46 31 41ZM33 44L35 50 36 45Z');
    head(ctx, blink, look + flight * 0.27);
    if (flight > 0.32) {
        openWing(ctx, beat);
    } else {
        foldedWing(ctx);
    }
    ctx.restore();
}

export function paintBooks(ctx: Brush) {
    ctx.clearRect(0, 0, 104, 88);
    shape(ctx, blue, 'M12 76H78L81 80 78 84H12V82H14V78H12Z');
    shape(ctx, sky, 'M15 78H76V82H15Z');
    shape(ctx, indigo, 'M15 80H66V81H15Z');
    shape(ctx, cyan, 'M24 69H72V71H70V75H72V77H23L20 74V71Z');
    shape(ctx, frost, 'M26 71H70V75H26Z');
    shape(ctx, sky, 'M34 73H70V74H34Z');
    shape(ctx, '#ad8de4', 'M55 73H60V81L57 79 55 81Z');
    shape(ctx, indigo, 'M6 84H93V85H6Z');
}
