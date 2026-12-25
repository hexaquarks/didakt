// Only explicit local destinations are actionable. A URI action can contain
// a fragment that looks exactly like a MuPDF page link.
function destination(annotation) {
    if (!annotation.Subtype || annotation.Subtype.asName() !== "Link") {
        return null;
    }

    // Hidden and NoView annotations have no on-screen interaction.
    var flags = annotation.F;
    if (flags && (flags.asNumber() & (2 | 32))) {
        return null;
    }

    var action = annotation.A;
    if (action && (!action.S || action.S.asName() !== "GoTo")) {
        return null;
    }

    var dest = action ? action.D : annotation.Dest;
    if (dest && (dest.isName() || dest.isString())) {
        dest = pdf.lookupDest(dest);
    }
    if (dest && dest.isDictionary()) {
        dest = dest.D;
    }
    if (!dest || !dest.isArray() || !dest[0].isIndirect()) {
        return null;
    }

    var index = pdf.findPageNumber(dest[0]);
    if (index < 0 || index >= count || pdf.findPage(index).asIndirect() !== dest[0].asIndirect()) {
        return null;
    }

    var kind = dest[1].asName();
    var left = null;
    var top = null;
    if (kind === "XYZ" && dest.length === 5) {
        left = dest[2];
        top = dest[3];
    } else if ((kind === "FitH" || kind === "FitBH") && dest.length === 3) {
        top = dest[2];
    } else if ((kind === "FitV" || kind === "FitBV") && dest.length === 3) {
        left = dest[2];
    } else if (kind === "FitR" && dest.length === 6) {
        for (var i = 2; i < 6; i++) {
            if (!dest[i] || !dest[i].isNumber()) {
                return null;
            }
        }
        left = dest[2];
        top = dest[5];
    } else if (kind !== "Fit" && kind !== "FitB") {
        return null;
    }
    if ((left && !left.isNumber()) || (top && !top.isNumber())) {
        return null;
    }

    // A quarter turn exchanges the two axes, including an omitted coordinate.
    var matrix = transform(index);
    var rotated = matrix[0] === 0;
    var point = Point.transform([
        left ? left.asNumber() : 0,
        top ? top.asNumber() : 0
    ], matrix);
    var box = bounds[index];
    return {
        page: index + 1,
        x: (rotated ? top : left) ? fraction(point[0], box[0], box[2]) : 0,
        y: (rotated ? left : top) ? fraction(point[1], box[1], box[3]) : 0
    };
}

var transforms = [];
function transform(index) {
    if (!transforms[index]) {
        transforms[index] = pdf.loadPage(index).getTransform();
    }
    return transforms[index];
}

function fraction(value, start, end) {
    return Math.max(0, Math.min(1, (value - start) / (end - start)));
}

function pageLinks(index) {
    var links = [];
    var annotations = pdf.findPage(index).Annots;
    if (!annotations || !annotations.isArray()) {
        return links;
    }

    var box = bounds[index];
    for (var i = 0; i < annotations.length; i++) {
        try {
            var annotation = annotations[i];
            var target = destination(annotation);
            if (!target || invalidBox(annotation.Rect)) {
                continue;
            }

            var rect = Rect.transform([0, 1, 2, 3].map(function (edge) {
                return annotation.Rect[edge].asNumber();
            }), transform(index));
            var source = {
                left: fraction(rect[0], box[0], box[2]),
                top: fraction(rect[1], box[1], box[3]),
                right: fraction(rect[2], box[0], box[2]),
                bottom: fraction(rect[3], box[1], box[3])
            };
            if (source.left < source.right && source.top < source.bottom) {
                links.push({ source: source, target: target });
            }
        } catch (error) {
            // A malformed annotation must not prevent reading the page.
        }
    }
    return links;
}

var links = [];
for (var index = 0; index < count; index++) {
    links.push(pageLinks(index));
}
print(JSON.stringify(links));
