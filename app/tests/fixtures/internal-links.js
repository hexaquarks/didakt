var pdf = new PDFDocument("app/tests/fixtures/continuous-pages.pdf");
var first = pdf.findPage(0);
var second = pdf.findPage(1);
var citation = [second, "XYZ", 60, 20, null];
pdf.getTrailer().Root.put("Dests", { citation: citation });

first.put("Annots", [
    { Subtype: "Link", Rect: [150, 280, 190, 310], F: 2, Dest: "citation" },
    { Subtype: "Link", Rect: [190, 280, 230, 310], F: 36, Dest: "citation" },
    { Subtype: "Link", Rect: [10, 280, 60, 310], F: 4, Dest: "citation" },
    { Subtype: "Link", Rect: [70, 280, 90, 310], A: { S: "URI", URI: "(#page=2)" } },
    { Subtype: "Link", Rect: [90, 280, 110, 310], A: { S: "GoToR", D: citation } },
    { Subtype: "Link", Rect: [110, 280, 130, 310], Dest: "missing" },
    { Subtype: "Link", Rect: [70, 280, 90, 310], Dest: [first, "XYZ", "bad", 42, null] },
    { Subtype: "Link", Rect: [70, 280, 90, 310], Dest: [first, "FitH"] },
    { Subtype: "Link", Rect: [130, 280, 150, 310], Dest: [first, "XYZ", 80, 60, null] }
]);
second.put("Annots", [
    { Subtype: "Link", Rect: [20, 5, 100, 35], A: { S: "GoTo", D: [first, "Fit"] } }
]);
var rotated = pdf.findPage(2);
rotated.put("MediaBox", [0, 0, 240, 320]);
rotated.put("CropBox", [20, 20, 220, 300]);
rotated.put("Rotate", 90);
rotated.put("Annots", [
    { Subtype: "Link", Rect: [40, 90, 80, 160], Dest: [rotated, "FitH", 160] }
]);
pdf.save(scriptArgs[0]);
