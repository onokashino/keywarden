#!/usr/bin/env python3
"""Strings of the Qt windows versus qt/locales/en.json.

  qt-i18n.py          check: every qsTr()/tr() string is translated and nothing is left over
  qt-i18n.py --list   print the strings that have no translation yet, as JSON
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
LITERAL = r'"((?:[^"\\]|\\.)*)"'
CALL = re.compile(r'\b(?:qsTr|tr)\(\s*' + LITERAL)


def used():
    found = set()
    for path in list((ROOT / "qt/qml").glob("*.qml")) + list((ROOT / "qt/src").glob("*.cpp")):
        for match in CALL.finditer(path.read_text(encoding="utf-8")):
            found.add(json.loads('"' + match.group(1) + '"'))
    return found


def main():
    catalog = json.loads((ROOT / "qt/locales/en.json").read_text(encoding="utf-8"))
    strings = used()
    missing = sorted(strings - catalog.keys())
    if "--list" in sys.argv:
        print(json.dumps({key: "" for key in missing}, ensure_ascii=False, indent=2))
        return 0
    extra = sorted(catalog.keys() - strings)
    # the same placeholders (%1, %2) must survive translation
    broken = sorted(key for key, value in catalog.items()
                    if sorted(re.findall(r"%\d", key)) != sorted(re.findall(r"%\d", value)))
    for title, keys in (("not translated", missing), ("not used in code", extra),
                        ("placeholders differ", broken)):
        for key in keys:
            print(f"{title}: {key!r}")
    return 1 if missing or extra or broken else 0


if __name__ == "__main__":
    sys.exit(main())
