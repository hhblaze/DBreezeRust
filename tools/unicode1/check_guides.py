"""Run the five ranked-search listings from each public application skill."""
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]
FILES = {
    "net": ("DBreeze/Documentation/LLM/DBreeze_skill.md", "### 9.1 BM25, BM25F and hybrid RRF"),
    "rust": ("DBreezeRust/_docs/DBreezeRust_skill.md", "## Ranked text and hybrid search"),
    "python": ("DBreezeRust/PythonCnnector/_docs/DBreeze_Python_skill.md", "## Choose a search profile"),
}


def run(stage):
    paths = [json.loads(row) for row in (stage / "build-rust.jsonl").read_text().splitlines() if row.startswith("{")]
    folders = {Path(f).parent for obj in paths if obj["reason"] == "compiler-artifact"
               for f in obj["filenames"] if f.endswith((".rlib", ".dll"))}
    deps = [f"-Ldependency={p}" for p in sorted(folders)]
    with tempfile.TemporaryDirectory(dir=stage) as home:
        home = Path(home)
        for language, (filename, header) in FILES.items():
            text = (ROOT / filename).read_text(encoding="utf-8-sig").split(header, 1)[1]
            examples = re.findall(r"^```(?:csharp|rust,no_run|python)\n(.*?)^```", text, re.M | re.S)[:5]
            assert len(examples) == 5
            outputs = []
            if language == "net":
                body = "using DBreeze;\nusing DBreeze.TextBM25;\n"
                for block in examples:
                    body += "{\n" + re.sub(r"^using DBreeze.*?;\n", "", block, flags=re.M) + "}\n"
                (home / "Program.cs").write_text(body, encoding="utf-8")
                project = home / "Guide.csproj"
                project.write_bytes(Path(__file__).with_name("Probe.csproj").read_bytes())
                subprocess.run(["dotnet", "build", project, "-c", "Release", "-v:q",
                                "--artifacts-path", home / "build", "-p:NuGetAudit=false",
                                "--disable-build-servers", f"-p:DBreezeDll={stage / 'net8/out/DBreeze.dll'}"],
                               cwd=home, check=True)
                outputs.append(subprocess.check_output(
                    ["dotnet", home / "build/bin/Guide/release/Guide.dll"], cwd=home).decode())
            elif language == "rust":
                for n, body in enumerate(examples):
                    if "fn main()" not in body:
                        body = "fn main() {\n" + body + "\n}"
                    source, exe = home / "example.rs", home / f"example{n}.exe"
                    source.write_text(body, encoding="utf-8")
                    subprocess.run(["rustc", "--edition", "2024", "-D", "warnings", "--extern",
                                    f"dbreeze={stage / 'target/release/libdbreeze.rlib'}", *deps, source, "-o", exe],
                                   cwd=home, check=True)
                    outputs.append(subprocess.check_output([exe], cwd=home).decode())
            else:
                for block in examples:
                    outputs.append(subprocess.check_output(
                        [stage / "venv/Scripts/python.exe", "-B", "-c", block], cwd=home).decode())
            output = "\n".join(outputs)
            assert "münchen / strasse / café / c-02" in output and "101 Pump seal" in output
            print("PASS five listings", language)


if __name__ == "__main__":
    run(Path(sys.argv[1]).resolve())
