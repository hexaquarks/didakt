var pdf = new PDFDocument("app/tests/fixtures/physical-pages.pdf");
pdf.findPage(0).put("Annots", [
    { Subtype: "Link", Rect: [25, 760, 150, 825], F: 4, Dest: [pdf.findPage(1), "Fit"] }
]);
pdf.save(scriptArgs[0]);
