import hashlib
import pathlib
import sys
import tarfile

binary = pathlib.Path(sys.argv[1])
target = sys.argv[2]
out = pathlib.Path(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)
archive = out / f"memo-{target}.tar.gz"
with tarfile.open(archive, "w:gz") as bundle:
    info = bundle.gettarinfo(str(binary), arcname="memo")
    info.mode = 0o755
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    with binary.open("rb") as source:
        bundle.addfile(info, source)
digest = hashlib.sha256(archive.read_bytes()).hexdigest()
archive.with_name(archive.name + ".sha256").write_text(f"{digest}  {archive.name}\n")
print(archive)
