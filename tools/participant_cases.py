"""Compare participant lifetimes and two-phase commits with DBreeze.Net8 1.149."""
from pathlib import Path
import shutil
import subprocess
import sys

import reference_samples


def compare(oracle, executable, *prefix):
    net = subprocess.check_output(["dotnet", str(oracle), "participant-cases"], timeout=180).splitlines()
    rust = subprocess.check_output([*prefix, str(executable)], timeout=240).splitlines()
    return reference_samples.check_samples("participant", net, rust)


def exchange(oracle, executable, root):
    root = Path(root).resolve()

    def invoke(engine, folder, phase):
        command = ["dotnet", oracle, "participant-files"] if engine == "N" else [executable]
        result = subprocess.run([*command, folder, phase], timeout=60)
        if result.returncode != (86 if phase == "stop" else 0):
            sys.exit(f"{engine} {folder} {phase} returned {result.returncode}")

    def check_markers(folder, prepared):
        for number in ("10000001", "10000002"):
            marker = (folder / (number + ".rhp")).read_bytes()
            # .rhp stores an order-preserving signed Int64, including zero.
            length = int.from_bytes(marker, "big") - (1 << 63)
            size = (folder / (number + ".rol")).stat().st_size
            if len(marker) != 8 or not 0 <= length <= size or (length > 0) != prepared:
                sys.exit(f"Unexpected marker in {folder} for {number}: {marker.hex()}")

    def disk_folder(build):
        path, = (root / build).glob("itr-*/10000001")
        return path.parent

    seeds = {"N": disk_folder("release"), "R": root / "rust"}
    seeds["R"].mkdir()
    invoke("R", seeds["R"], "seed")
    for label, creator, writer in (("A", "N", "R"), ("B", "R", "N"),
                                   ("C", "R", "R"), ("D", "N", "N"),
                                   ("E", "N", "N"), ("F", "R", "R")):
        folder = root / label
        folder.mkdir()
        for number in ("10000001", "10000002"):
            for suffix in ("", ".rol", ".rhp"):
                shutil.copyfile(seeds[creator] / (number + suffix), folder / (number + suffix))
        reader = "R" if writer == "N" else "N"
        check_markers(folder, False)
        if label in ("E", "F"):
            invoke(writer, folder, "stop")
            check_markers(folder, True)
            invoke(reader, folder, "initial")
            check_markers(folder, False)
            invoke(writer, folder, "initial")
            writer, reader = reader, writer
        invoke(writer, folder, "finish")
        check_markers(folder, False)
        invoke(reader, folder, "changed")
        invoke(writer, folder, "changed")
        print(f"PASS manual LTrie {label}, direct and nested files")
    invoke("R", seeds["N"], "official")
    if (root / "hooks").is_dir():
        invoke("R", disk_folder("hooks"), "hooks")
        print("PASS Rust read of 1.149 journal participants and failed finish retry")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--files"]:
        exchange(*sys.argv[2:])
    else:
        compare(*sys.argv[1:])
