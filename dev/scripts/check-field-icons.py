"""Read-only field icon resource, picker projection and provenance checks."""
from pathlib import Path
import hashlib
import json
import re
import xml.etree.ElementTree as ET


def main():
    root = Path(__file__).resolve().parents[2]
    icons = root / "assets/icons"
    provenance = json.loads((icons / "FIELD_ICONS_PROVENANCE.json").read_text(encoding="utf-8"))
    assets = provenance["assets"]
    assert len(assets) == 14
    assert not (icons / "fields").exists(), "Obsolete field resource directory remains"
    names, digests = set(), set()
    for asset in assets:
        destination = root / asset["destination"]
        assert destination.parent == icons and destination.suffix == ".svg"
        assert destination.name not in names
        names.add(destination.name)
        data = destination.read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        assert digest == asset["source_sha256"].lower() == asset["destination_sha256"].lower()
        assert digest not in digests, "Duplicate SVG bytes in field palette"
        digests.add(digest)
        svg = ET.fromstring(data)
        assert svg.tag == "{http://www.w3.org/2000/svg}svg" and svg.get("viewBox")
        for element in svg.iter():
            assert element.tag.rsplit("}", 1)[-1] not in {"script", "image", "foreignObject"}
            for attribute, value in element.attrib.items():
                if attribute.rsplit("}", 1)[-1] == "href":
                    assert value.startswith("#"), "Nonlocal SVG dependency"
    slint = (root / "src/field_icons.slint").read_text(encoding="utf-8")
    entries = re.findall(r'index == (\d+) \? @image-url\("([^"]+)"\)', slint)
    assert len(entries) == 13
    projected = {int(index): Path(path).name for index, path in entries}
    assert set(projected) == set(range(1, 14))
    projected[0] = Path(re.findall(r'@image-url\("([^"]+)"\)', slint)[-1]).name
    owner = (root / "src/ui/field_settings.rs").read_text(encoding="utf-8")
    choices = re.search(r"pub const ICONS:.*?= \[(.*?)\];", owner, re.S).group(1)
    choices = re.findall(r"FieldIcon::(\w+)", choices)
    assert len(choices) == len(set(choices)) == 14 and choices[0] == "AllSongs"
    for index, variant in enumerate(choices):
        filename = re.sub(r"(?<!^)(?=[A-Z])", "-", variant).lower() + ".svg"
        assert projected[index] == filename, (index, variant)
    assert names == set(projected.values())
    editor = (root / "src/field_editor.slint").read_text(encoding="utf-8")
    labels = json.loads(re.search(r"icon-labels: (\[.*?\]);", editor).group(1))
    rust_labels = re.search(r"pub const ICON_LABELS:.*?= (\[.*?\]);", owner, re.S).group(1)
    assert labels == re.findall(r'"([^"]+)"', rust_labels) and len(labels) == len(choices)
    references = 0
    for file in (root / "src").rglob("*.slint"):
        text = file.read_text(encoding="utf-8")
        assert "icons/fields/" not in text
        for path in re.findall(r'@image-url\("([^"]+)"\)', text):
            assert (file.parent / path).is_file(), (str(file), path)
            references += 1
    print(json.dumps({"status": "passed", "field_svg_identities": len(assets),
                      "distinct_svg_contents": len(digests), "picker_entries": len(choices),
                      "resolved_slint_image_references": references,
                      "prior_project_required_for_check_or_build": False}, indent=2))


if __name__ == "__main__":
    main()
