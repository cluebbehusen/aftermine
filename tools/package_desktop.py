"""Packages a desktop build of the shell for players.

The package is one folder: the executable with the `assets/` and `scenarios/`
it reads beside it, which is how a packaged copy finds its resources (see
`bundle_resources_beside` in shell/src/paths.rs). Files the game never reads
stay out, as in the Apple bundles (apple/build_rust.sh). The folder is then
zipped for Windows or tarred for Linux, which keeps the executable bit.

    uv run tools/package_desktop.py --binary target/dist/Aftermine \\
        --name Aftermine-linux --format gztar --out packages
"""

import argparse
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def unread_assets(directory: str, names: list[str]) -> set[str]:
    """The files under assets/ the game never reads: the loose sprite PNGs the
    atlas pages already hold, the window icons, font and sound manifest the
    executable compiles in, and notes for developers."""
    folder = Path(directory)
    skipped = {name for name in names if name == ".DS_Store"}
    if folder.name == "sprites":
        skipped |= {
            name
            for name in names
            if name.endswith(".png") and not name.startswith("atlas")
        }
    if folder.name == "fonts":
        skipped |= {name for name in names if name != "OFL.txt"}
    if folder.name == "sounds":
        skipped |= {"manifest.json"} & set(names)
    if folder == ROOT / "assets":
        skipped |= {"icon"} & set(names)
    return skipped


def package(binary: Path, name: str, archive_format: str, out: Path) -> Path:
    staging = out / name
    shutil.rmtree(staging, ignore_errors=True)
    staging.mkdir(parents=True)
    shutil.copy2(binary, staging / binary.name)
    shutil.copytree(ROOT / "assets", staging / "assets", ignore=unread_assets)
    shutil.copytree(ROOT / "scenarios", staging / "scenarios")
    archive = shutil.make_archive(
        str(out / name), archive_format, root_dir=out, base_dir=name
    )
    return Path(archive)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--name", required=True, help="the folder and archive name")
    parser.add_argument("--format", choices=["zip", "gztar"], required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    archive = package(args.binary, args.name, args.format, args.out)
    print(f"wrote {archive}")


if __name__ == "__main__":
    main()
