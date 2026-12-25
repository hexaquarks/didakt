// Only explicit local destinations are actionable. A URI action can contain
// a fragment that looks exactly like a MuPDF page link.
function destination(annotation) {
    if (!annotation.Subtype || annotation.Subtype.asName() !== "Link") {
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
    var x = 0;
    var y = 0;
    if (kind === "XYZ" || kind === "FitH" || kind === "FitBH" || kind === "FitR") {
        var top = 2;
        if (kind === "XYZ") {
            top = 3;
        } else if (kind === "FitR") {
            top = 5;
        }
        var left = kind === "XYZ" || kind === "FitR" ? dest[2] : null;
        var point = Point.transform([
            left ? left.asNumber() : 0,
            dest[top] ? dest[top].asNumber() : 0
        ], transform(index));
        var box = bounds[index];
        if (left) {
            x = fraction(point[0], box[0], box[2]);
        }
        if (dest[top]) {
            y = fraction(point[1], box[1], box[3]);
        }
    } else if (kind !== "Fit" && kind !== "FitB") {
        return null;
    }

    return { page: index + 1, x: x, y: y };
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
