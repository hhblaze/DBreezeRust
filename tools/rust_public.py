"""Compare two public dbreeze rustdoc inventories generated with the same compiler.

This complements the .NET catalog with Rust-only methods and helpers. Its
scope is the public documentation. Hidden exports require separate tests.
"""
import argparse
from collections import Counter
from html import unescape
from pathlib import Path
import re


def signature(markup):
    text = unescape(re.sub(r"<[^>]+>", "", markup))
    # Rust permits an unused parameter to have a leading underscore.
    text = re.sub(r"([(,]\s*)_([A-Za-z]\w*)\s*:(?!:)", r"\1\2:", text)
    # Rustdoc adds a trailing comma when wrapping the argument list.
    # Retain the comma in single-element tuple types such as (u8,).
    text = re.sub(r",\s*\n\s*\)", ")", text)
    return re.sub(r"\(\s+", "(", " ".join(text.split()))


def inventory(directory):
    index = (directory / "all.html").read_text(encoding="utf-8")
    pages = set(re.findall(r'href="((?:\w+/)*\w+\.\w+\.html)"', index))
    if "struct.Transaction.html" not in pages:
        raise ValueError(f"No dbreeze public index in {directory}")
    result = set()
    for path in sorted(pages):
        body = (directory / path).read_text(encoding="utf-8")
        kind = Path(path).name.split(".")[0]
        result.add((path, "page", ""))
        if kind in {"fn", "type", "constant", "static"}:
            declaration = re.search(r'<pre class="rust item-decl"><code>(.*?)</code></pre>', body, re.S)
            if not declaration:
                raise ValueError(f"Missing declaration in {path}")
            result.add((path, kind, signature(declaration[1])))
        for label, name in re.findall(r'id="(structfield|variant)\.(\w+)"', body):
            result.add((path, label, name))
        # Exclude inherited methods such as str::len on DbUtf8, and
        # implementations Rustdoc lists under a trait's declarations.
        body = re.split(r'<h2 id="(?:deref-methods-|trait-implementations"|implementors"|'
                        r'synthetic-implementations"|blanket-implementations")', body, 1)[0]
        owner = ""
        for section in body.split('<section id="')[1:]:
            if section.startswith("impl-"):
                declaration = re.search(r'<h3 class="code-header">(.*?)</h3>', section, re.S)
                if not declaration:
                    raise ValueError(f"Missing impl declaration in {path}")
                # Row<f32> and Row<f64> can offer the same method signature.
                owner = signature(declaration[1]) + " :: "
                continue
            label = section.split(".", 1)[0]
            if label not in {"method", "tymethod", "associatedconstant", "associatedtype"}:
                continue
            attrs, _, section = section.partition(">")
            if "trait-impl" in attrs:
                continue
            header = section.partition("</section>")[0]
            decl = re.search(r'<h4 class="code-header">(.*?)</h4>', header, re.S)
            if not decl:
                raise ValueError(f"Missing member in {path} at {attrs}")
            member = signature(decl[1])
            if member.startswith("pub ") or kind == "trait":
                result.add((path, label, owner + member))
    if not any(label == "method" and path == "struct.Transaction.html" for path, label, _ in result):
        raise ValueError(f"No public Transaction methods in {directory}")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path, help="Previous doc/dbreeze directory")
    parser.add_argument("current", type=Path, help="Current doc/dbreeze directory")
    args = parser.parse_args()
    old, new = inventory(args.previous), inventory(args.current)
    for title, entries in (("Previous", old), ("Current", new), ("Added", new - old)):
        print(title, dict(sorted(Counter(label for _, label, _ in entries).items())))
    for record in sorted(old - new):
        print("Review", *record)
    if old - new:
        raise SystemExit(f"Review {len(old - new)} missing or changed Rust declarations")
    print("PASS retained public Rust declarations")


if __name__ == "__main__":
    main()
