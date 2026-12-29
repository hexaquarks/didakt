// mutool pages omits inherited page attributes. Use the renderer's bounds so
// the reader sees the same crop, rotation and scaling as mutool draw.
var pdf = new PDFDocument(scriptArgs[0]);
if (pdf.needsPassword()) {
    throw new Error("PDF requires a password");
}

function pageBounds(index) {
    // MuPDF supplies a default sheet for empty boxes. Reject these before
    // publishing a staged download, even if only a later page is damaged.
    var page = pdf.findPage(index);
    var media = page.getInheritable("MediaBox");
    var crop = page.getInheritable("CropBox");
    if (invalidBox(media) || (crop && invalidBox(crop))) {
        throw new Error("Invalid PDF page box");
    }

    return pdf.loadPage(index).getBounds();
}

function invalidBox(box) {
    if (!box || !box.isArray() || box.length !== 4) {
        return true;
    }

    for (var i = 0; i < box.length; i++) {
        if (!box[i] || !box[i].isNumber()) {
            return true;
        }
    }

    return box[0].asNumber() === box[2].asNumber() ||
        box[1].asNumber() === box[3].asNumber();
}

var bounds = [];
var count = pdf.countPages();
if (scriptArgs.length > 1 && count > Number(scriptArgs[1])) {
    throw new Error("PDF exceeds the discovery page limit");
}

for (var index = 0; index < count; index++) {
    bounds.push(pageBounds(index));
}

print(JSON.stringify(bounds));

// Archive metadata can point to image-only scans. Require a rendered first
// page and a usable text layer across the article, including its body.
function verifyReadable() {
    var thumbnailSide = 384;
    var first = bounds[0];
    var scale = thumbnailSide / Math.max(first[2] - first[0], first[3] - first[1]);
    var pixels = pdf.loadPage(0).toPixmap(Matrix.scale(scale, scale), ColorSpace.DeviceGray, false);
    var background = pixels.getSample(0, 0, 0);
    var visible = false;
    for (var y = 0; y < pixels.getHeight() && !visible; y++) {
        for (var x = 0; x < pixels.getWidth(); x++) {
            if (pixels.getSample(x, y, 0) !== background) {
                visible = true;
                break;
            }
        }
    }
    if (!visible) {
        throw new Error("Blank first page");
    }

    var minimumLetters = 500;
    var minimumPageLetters = 100;
    var minimumFraction = 0.8;
    var total = 0;
    var readable = 0;
    for (var i = 0; i < count; i++) {
        var text = pdf.loadPage(i).toStructuredText().asText();
        var letters = text.replace(/[^a-zA-Z]/g, "").length;
        total += letters;
        if (letters >= minimumPageLetters) {
            readable++;
            if (total >= minimumLetters && readable >= count * minimumFraction) {
                return;
            }
        }
    }
    if (total < minimumLetters || readable < count * minimumFraction) {
        throw new Error("Insufficient article text");
    }
}

if (scriptArgs[2] === "readable") {
    verifyReadable();
}
