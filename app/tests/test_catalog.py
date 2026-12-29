import importlib.util
import shutil
import tempfile
import unittest
from pathlib import Path

# Load this checkout's generator even if a package named tools is installed.
GENERATOR = Path(__file__).resolve().parents[2] / "tools" / "taxonomy" / "catalog.py"
spec = importlib.util.spec_from_file_location("didakt_catalog", GENERATOR)
catalog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(catalog)


class CatalogTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = catalog.build()
        cls.routes = cls.data["routes"]
        cls.nodes = cls.data["nodes"]

    def subject(self, code):
        return self.nodes[self.data["codes"][code.casefold()]]

    def test_biomedical_scopes_keep_existing_ids(self):
        expected = {
            "epmc:cardiology": "d033",
            "epmc:public-health": "d062",
            "epmc:molecular-biology": "d100",
            "epmc:neuroscience": "d110",
            "epmc:aging": "d091",
            "epmc:genomics": "d401",
        }
        for key, subject_id in expected.items():
            self.assertEqual(self.routes["europe_pmc"][key], subject_id)

        self.assertNotIn("europe_pmc", self.subject("cs.AI")["native"])

    def test_all_life_and_health_sciences_subjects_have_biomedical_queries(self):
        for node in self.nodes.values():
            if not node["code"]:
                self.assertNotIn("europe_pmc", node["native"])
                continue

            ancestor = node
            while ancestor["parent"]:
                if ancestor["parent"] in ("d005", "d008"):
                    self.assertIn("europe_pmc", node["native"], node["name"])
                    break

                ancestor = self.nodes[ancestor["parent"]]

    def test_doaj_scopes_are_reviewed_visible_subjects(self):
        routes = self.routes["doaj"]
        self.assertEqual(routes["doaj:linguistics"], "d226")
        self.assertEqual(routes["doaj:signal-processing"], "d145")
        self.assertTrue(set(self.data["fields"]).issubset(routes.values()))
        for node in self.nodes.values():
            if not node["code"] or not node["parent"] or node["name"].startswith("Other "):
                self.assertNotIn("doaj", node["native"])

    def test_doaj_rejects_unknown_classes_and_ambiguous_scopes(self):
        for row in (
            "d307\tdoaj:invalid\tUNKNOWN\t-",
            "d307\tdoaj:invalid\t-\t-",
            "d307\tdoaj:invalid\t-\tart OR *",
            "d307\tdoaj:linguistics\t-\tcomputing",
            "d001\tdoaj:invalid\t-\tphysics",
        ):
            with self.subTest(row=row), tempfile.TemporaryDirectory() as folder:
                root = Path(folder) / "catalog"
                shutil.copytree(catalog.REGISTRY, root)
                with (root / "doaj.tsv").open("a") as source:
                    source.write(row + "\n")
                with self.assertRaises(ValueError):
                    catalog.build(root)

    def test_vertical_slice(self):
        ai = self.subject("cs.AI")
        self.assertEqual(ai["name"], "Artificial Intelligence")
        self.assertEqual(ai["native"]["openalex"], ["subfield:1702"])
        self.assertEqual(ai["native"]["arxiv"], ["cs.AI"])
        self.assertNotIn("comp.ai", self.data["codes"])

        learning = self.subject("cs.LG")
        self.assertEqual(learning["parent"], ai["id"])
        self.assertEqual(learning["native"]["arxiv"], ["cs.LG", "stat.ML"])
        self.assertFalse(learning["native"]["openalex"])

        cancer = self.subject("mol.CR")
        oncology = self.subject("med.ONC")
        self.assertIn(oncology["id"], cancer["related"])
        self.assertNotEqual(cancer["parent"], oncology["parent"])

        node = self.subject("astro.GA")
        for code in ("astro", "phys", "phySci"):
            node = self.nodes[node["parent"]]
            self.assertEqual(node["code"], code)

        self.assertIsNone(node["parent"])

    def test_fields_are_the_only_browse_roots_and_cover_every_descendant(self):
        fields = self.data["fields"]
        names = [self.nodes[key]["name"].lower() for key in fields]
        self.assertEqual(names, sorted(names))
        self.assertEqual(len(fields), 26)

        native = self.routes["openalex"]
        domains = {value for key, value in native.items() if key.startswith("domain:")}
        self.assertEqual(set(fields), {value for key, value in native.items() if key.startswith("field:")})
        for node in self.nodes.values():
            if node["id"] in domains:
                continue

            while node["id"] not in fields:
                node = self.nodes[node["parent"]]
            self.assertIn(node["parent"], domains)

    def test_short_codes_preserve_original_search_keys(self):
        aliases = self.data["aliases"]
        codes = self.data["codes"]
        self.assertTrue(codes.keys().isdisjoint(aliases))
        self.assertTrue(all(len(code) <= catalog.MAX_CODE_LENGTH for code in codes))

        for key, subject_id in self.routes["arxiv"].items():
            normalized = key.casefold()
            self.assertEqual(codes.get(normalized, aliases.get(normalized)), subject_id)

        examples = {
            "physics": "phys",
            "phys.BIO": "mol.BP",
            "phys.CHM": "chem.CP",
            "phys.GEO": "geo.GPH",
            "physics.acc-ph": "phys.ACC",
            "physics.app-ph": "phys.APP",
            "physics.ao-ph": "phys.AO",
            "astro-ph.GA": "astro.GA",
            "cond-mat.stat-mech": "cm.SM",
            "chemeng.CAT": "che.CAT",
            "math.GeoTop": "math.GEO",
        }
        for old, new in examples.items():
            self.assertEqual(aliases[old.casefold()], self.subject(new)["id"])

    def test_reject_alias_collisions(self):
        registry = self.registry_copy()
        aliases = registry / "aliases.tsv"
        original = aliases.read_text()

        for key in ("Phys", "PHYSICS", "Physics.Acc-Ph", "COMP.AI"):
            with self.subTest(key=key):
                aliases.write_text(original + f"{key}\td003\n")
                with self.assertRaisesRegex(ValueError, "alias|duplicate key"):
                    catalog.build(registry)

    def test_explorer_names_every_provider_with_a_route(self):
        expected = {
            "arxiv": "arXiv",
            "openalex": "OpenAlex",
            "europe_pmc": "Europe PMC",
            "doaj": "DOAJ",
            "hal": "HAL",
            "psyarxiv": "PsyArXiv",
            "osti": "OSTI",
            "worldbank": "World Bank",
            "elife": "eLife",
            "usgs": "USGS",
        }
        self.assertEqual(set(self.routes), set(expected))
        self.assertEqual(self.data["provider_names"], expected)

    def test_complete_bidirectional_lookup(self):
        self.assertEqual(len(self.routes["arxiv"]), 155)
        topics = [key for key in self.routes["openalex"] if key.startswith("topic:")]
        self.assertEqual(len(topics), 4516)

        for provider, routes in self.routes.items():
            for key, subject_id in routes.items():
                self.assertIn(key, self.nodes[subject_id]["native"][provider])

        for node in self.nodes.values():
            for provider, keys in node["native"].items():
                for key in keys:
                    self.assertEqual(self.routes[provider][key], node["id"])

        for key in topics:
            topic = self.nodes[self.routes["openalex"][key]]
            self.assertIsNone(topic["code"])
            self.assertTrue(self.nodes[topic["parent"]]["code"])

    def test_repository_scopes_keep_exact_native_categories(self):
        cases = [
            ("hal:soft-condensed-matter", "d361", "2.phys.cond.cm-scm"),
            ("hal:statistical-mechanics", "d362", "2.phys.cond.cm-sm"),
            ("hal:literature-and-literary-theory", "d227", "1.shs.litt"),
            ("hal:aquatic-science", "d082", "2.sdv.sa.stp"),
            ("psyarxiv:experimental-and-cognitive-psychology", "d256", "5b4e7427c6983001430b6c8c"),
            ("osti:materials-science", "d191", "36"),
            ("worldbank:development", "d266", "WPS"),
            ("elife:neuroscience", "d110", "neuroscience"),
            ("usgs:water-science-and-technology", "d190", "groundwater"),
        ]
        for key, subject_id, code in cases:
            with self.subTest(key=key):
                provider = key.split(":")[0]
                self.assertEqual(self.routes[provider][key], subject_id)
                self.assertIn(code, self.data["filters"][key])

        for provider in ("hal", "psyarxiv", "osti", "worldbank", "elife", "usgs"):
            self.assertTrue(self.routes[provider])
            for key, subject_id in self.routes[provider].items():
                node = self.nodes[subject_id]
                self.assertTrue(node["code"])
                self.assertTrue(node["parent"])
                self.assertEqual(node["native"][provider], [key])
                self.assertTrue(self.data["labels"][provider][key])

    def test_one_policy_series_cannot_stand_in_for_an_econometrics_filter(self):
        self.assertNotIn("worldbank:economics-and-econometrics", self.routes["worldbank"])
        self.assertEqual(
            [key for key in self.routes["worldbank"] if self.data["filters"][key] == ["WPS"]],
            ["worldbank:development"],
        )

    def test_bad_repository_assignments_fail_offline(self):
        registry = self.registry_copy()
        path = registry / "repositories.tsv"
        original = path.read_text()
        for record in [
            "d001\thal:domain\t0.phys",
            "d002\thal:duplicate\t0.phys",
            "d014\thal:invalid\t0.unknown",
            "d014\tunknown:physics\t0.phys",
            "d014\tosti:twice\t37,37",
            "d014\tpsyarxiv:missing\t-",
        ]:
            with self.subTest(record=record):
                path.write_text(original + record + "\n")
                with self.assertRaisesRegex(ValueError, "repository"):
                    catalog.build(registry)

    def test_unknown_labels_have_no_invented_destination(self):
        self.assertIsNone(self.routes["openalex"].get("topic:Tunknown"))
        self.assertIsNone(self.routes["arxiv"].get("cs.UNKNOWN"))
        self.assertIsNone(self.routes.get("medrxiv"))

    def registry_copy(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        return shutil.copytree(catalog.REGISTRY, Path(directory.name) / "catalog")

    def test_assignments_are_independent_of_row_order(self):
        registry = self.registry_copy()
        for path in registry.glob("*.tsv"):
            header, *rows = path.read_text().splitlines()
            path.write_text("\n".join([header, *reversed(rows)]) + "\n")

        reordered = catalog.build(registry)
        self.assertEqual(self.data, reordered)
        self.assertEqual(catalog.review_html(self.data), catalog.review_html(reordered))

    def test_reject_invalid_assignments(self):
        registry = self.registry_copy()
        subjects = registry / "subjects.tsv"
        original = subjects.read_text()

        cases = [
            ("d003\td002", "d003\t", "Incomplete row"),
            ("d003\td002", "d003\td99999", "Invalid parent"),
            ("d004\td003", "d004\td004", "cycle"),
            ("d004\td003", "d004\td001", "Non-field"),
            ("d004\td003", "d004\t-", "Missing domain"),
            ("d004\td003", "d004\td013", "excessive depth"),
            ("d004\td003", "d003\td003", "duplicate key"),
            ("\tcs.LG\t", "\tCS.AI\t", "duplicate key"),
            ("\tcs.LG\t", "\tcomp.AI\t", "retired code"),
            ("\tcs.LG\t", "\tmath.IT\t", "shadows"),
            ("Machine Learning", "Artificial Intelligence", "duplicate key"),
            ("cs.LG,stat.ML", "cs.LG,cs.AI", "duplicate key"),
            ("cs.LG,stat.ML", "cs.LG", "Unmapped"),
            ("cs.LG,stat.ML", "cs.LG,stat.Old", "Unknown or retired"),
        ]
        for before, after, error in cases:
            with self.subTest(after=after):
                self.assertIn(before, original)
                subjects.write_text(original.replace(before, after, 1))
                with self.assertRaisesRegex(ValueError, error):
                    catalog.build(registry)


if __name__ == "__main__":
    unittest.main()
