#!/usr/bin/env python3
"""Copy the Ubuntu 24.04 runner's deb822 sources using canonical HTTPS URIs."""

import re
import sys
from pathlib import Path


def canonical_sources(source: str) -> str:
    result = []
    for stanza in re.split(r"\n[ \t]*\n", source.strip()):
        lines = stanza.splitlines()
        fields = {}
        current = None
        for index, line in enumerate(lines):
            if line.startswith("#"):
                continue
            if line.startswith((" ", "\t")):
                if current is None:
                    raise ValueError("deb822 continuation without a field")
                fields[current][1].append(index)
                fields[current][0].append(line.strip())
                continue
            match = re.fullmatch(r"([A-Za-z][A-Za-z-]*):[ \t]*(.*)", line)
            if not match:
                raise ValueError("unsupported deb822 line")
            current = match[1].lower()
            if current in fields:
                raise ValueError(f"duplicate deb822 field: {current}")
            fields[current] = ([match[2]], [index])
        if not fields:  # Keep standalone comments.
            result.append(stanza)
            continue
        required = {"types", "uris", "suites", "components", "signed-by"}
        if set(fields) != required:
            raise ValueError("expected only Types, URIs, Suites, Components, Signed-By")

        def values(name):
            return " ".join(fields[name][0]).split()

        if not values("types") or not set(values("types")) <= {"deb", "deb-src"}:
            raise ValueError("unsupported source types")
        if not values("components") or not set(values("components")) <= {
            "main", "restricted", "universe", "multiverse"
        }:
            raise ValueError("unsupported Ubuntu components")
        if values("signed-by") != ["/usr/share/keyrings/ubuntu-archive-keyring.gpg"]:
            raise ValueError("expected the runner's Ubuntu archive signing key")
        allowed_uris = {
            "mirror+file:/etc/apt/apt-mirrors.txt",
            "http://archive.ubuntu.com/ubuntu", "https://archive.ubuntu.com/ubuntu",
            "http://security.ubuntu.com/ubuntu", "https://security.ubuntu.com/ubuntu",
        }
        uris = values("uris")
        if not uris or any(uri.rstrip("/") not in allowed_uris for uri in uris):
            raise ValueError("unsupported Ubuntu source URI")
        suites = values("suites")
        if not suites or len(set(suites)) != len(suites) or not set(suites) <= {
            "noble", "noble-updates", "noble-backports", "noble-security"
        }:
            raise ValueError("expected Ubuntu 24.04 release/security suites")

        # A mixed stanza needs two copies so security uses its dedicated endpoint.
        for security in (False, True):
            selected = [suite for suite in suites if (suite == "noble-security") == security]
            if not selected:
                continue
            replacements = {
                "uris": "URIs: https://" + ("security" if security else "archive")
                + ".ubuntu.com/ubuntu",
            }
            if selected != suites:
                replacements["suites"] = "Suites: " + " ".join(selected)
            output = list(lines)
            omitted = set()
            for name, value in replacements.items():
                indexes = fields[name][1]
                output[indexes[0]] = value
                omitted.update(indexes[1:])
            result.append("\n".join(line for index, line in enumerate(output) if index not in omitted))
    if not any(line.lower().startswith("types:") for line in "\n".join(result).splitlines()):
        raise ValueError("no Ubuntu sources found")
    return "\n\n".join(result) + "\n"


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: ubuntu_sources.py INPUT.sources OUTPUT.sources")
    try:
        normalized = canonical_sources(Path(sys.argv[1]).read_text())
        # Never overwrite the runner's configuration or an existing file.
        with Path(sys.argv[2]).open("x") as output:
            output.write(normalized)
    except (OSError, ValueError) as error:
        raise SystemExit(f"Ubuntu source normalization failed: {error}") from error


if __name__ == "__main__":
    main()
