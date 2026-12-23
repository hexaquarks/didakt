// MuPDF resolves named destinations and applies the page's crop and rotation.
var pdf = new PDFDocument(scriptArgs[0]);
var pageCount = pdf.countPages();
var maxEntries = 4096;
var maxTitleLength = 512;

function destination(uri) {
    if (!uri || uri[0] !== "#") {
        return null;
    }

    try {
        var target = pdf.resolveLinkDestination(uri);
        if (!target || !(target.page >= 0 && target.page < pageCount)) {
            return null;
        }

        var bounds = pdf.loadPage(target.page).getBounds();
        return {
            page: target.page + 1,
            left: fraction(target.x, bounds[0], bounds[2]),
            top: fraction(target.y, bounds[1], bounds[3])
        };
    } catch (error) {
        // A broken bookmark must not hide its siblings or children.
        return null;
    }
}

function fraction(value, start, end) {
    if (!isFinite(value) || value === null || end <= start) {
        return 0;
    }
    return Math.max(0, Math.min(1, (value - start) / (end - start)));
}

// Keep the wire format flat even for deeply nested outlines.
var entries = [];
var stack = [{items: pdf.loadOutline() || [], next: 0, parent: null}];
while (stack.length && entries.length < maxEntries) {
    var level = stack[stack.length - 1];
    if (level.next >= level.items.length) {
        stack.pop();
        continue;
    }

    var item = level.items[level.next++];
    var index = entries.length;
    entries.push({
        title: (item.title || "").slice(0, maxTitleLength),
        parent: level.parent,
        destination: destination(item.uri)
    });

    if (item.down) {
        stack.push({items: item.down, next: 0, parent: index});
    }
}
print(JSON.stringify(entries));
