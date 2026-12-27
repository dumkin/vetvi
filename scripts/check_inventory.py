"""Validate a local SBOM against the pinned CycloneDX schema. Requires jsonschema."""

import argparse
import json
from pathlib import Path

import jsonschema

import package

SCHEMA_SHA256 = "1ebcb88a2c845ecb6ff7bee7aeabdff9422cb0347f3d6875b241bd444b7e098f"


def validate(candidate, schema):
    package.verify(candidate)
    package.check(package.sha256(schema) == SCHEMA_SHA256, "Review changed CycloneDX 1.6 schema")
    definitions = json.loads(schema.read_text(encoding="utf-8"))
    [file] = candidate.glob("*.cdx.json")
    bom = json.loads(file.read_text(encoding="utf-8"))
    jsonschema.Draft7Validator(definitions).validate(bom)
    components = bom["components"] + [bom["metadata"]["component"]]
    identifiers = {c["bom-ref"] for c in components}
    package.check(len(identifiers) == len(components), "duplicate SBOM identifiers")
    package.check({d["ref"] for d in bom["dependencies"]} == identifiers, "partial dependency graph")
    for dep in bom["dependencies"]:
        package.check(set(dep["dependsOn"]) <= identifiers, "unknown component in dependency list")
    print(f"Validated {len(components)} components including the application")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("schema", type=Path)
    args = parser.parse_args()
    validate(args.candidate, args.schema)
