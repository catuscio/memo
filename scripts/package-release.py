import hashlib
import pathlib
import sys
import tarfile

binary = pathlib.Path(sys.argv[1])
target = sys.argv[2]
out = pathlib.Path(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)
archive = out / f"tote-{target}.tar.gz"
with tarfile.open(archive, "w:gz") as bundle:
    license_path = pathlib.Path(__file__).resolve().parent.parent / "LICENSE"
    for source_path, name, mode in ((binary, "tote", 0o755), (license_path, "LICENSE", 0o644)):
        info = bundle.gettarinfo(str(source_path), arcname=name)
        info.mode = mode
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        with source_path.open("rb") as source:
            bundle.addfile(info, source)

digest = hashlib.sha256(archive.read_bytes()).hexdigest()
archive.with_name(archive.name + ".sha256").write_text(f"{digest}  {archive.name}\n")
print(archive)
