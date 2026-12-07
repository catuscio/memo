import hashlib
import io
import os
import pathlib
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent


class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="memo-installer-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = pathlib.Path(self.temp.name)
        self.home = self.root / "home with spaces"
        self.home.mkdir()
        self.tools = self.root / "tools"
        self.tools.mkdir()
        self.assets = self.root / "assets"
        self.assets.mkdir()
        self.env = dict(os.environ, HOME=str(self.home), SHELL="/bin/zsh", PATH=f"{self.tools}:{os.defpath}")
        self.env.pop("MEMO_VERSION", None)
        self.env.pop("MEMO_INSTALL_DIR", None)
        self.env.pop("ZDOTDIR", None)
        self.env.update(MEMO_TEST_ASSETS=str(self.assets), MEMO_TEST_OS="Darwin", MEMO_TEST_ARCH="arm64")
        self.tool("uname", "import os,sys\nprint(os.environ['MEMO_TEST_OS' if sys.argv[1]=='-s' else 'MEMO_TEST_ARCH'])\n")
        self.tool("curl", """import os,pathlib,shutil,sys
args=sys.argv[1:]
url=next(a for a in args if a.startswith('https://'))
if url.endswith('/latest'):
    print('https://github.com/catuscio/memo/releases/tag/v0.1.0',end='')
else:
    source=pathlib.Path(os.environ['MEMO_TEST_ASSETS'])/url.rsplit('/',1)[1]
    if not source.exists(): sys.exit(22)
    shutil.copyfile(source,args[args.index('-o')+1])
""")
        for target in ("aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"):
            asset = self.assets / f"memo-{target}.tar.gz"
            payload = f"binary for {target}".encode()
            with tarfile.open(asset, "w:gz") as archive:
                entry = tarfile.TarInfo("memo")
                entry.size = len(payload)
                entry.mode = 0o755
                archive.addfile(entry, io.BytesIO(payload))
            asset.with_name(asset.name + ".sha256").write_text(f"{hashlib.sha256(asset.read_bytes()).hexdigest()}  {asset.name}\n")

    def tool(self, name, script):
        path = self.tools / name
        path.write_text(f"#!{sys.executable}\n" + script)
        path.chmod(0o755)

    def run_installer(self):
        return subprocess.run(["/bin/sh", str(ROOT / "install.sh")], env=self.env, text=True, capture_output=True)

    def test_default_install_and_update_preserve_shell_configuration(self):
        profile = self.home / ".zshrc"
        profile.write_text("export EXISTING_SETTING=yes\n")
        for _ in range(2):
            result = self.run_installer()
            self.assertEqual(result.returncode, 0, result.stderr)
        binary = self.home / ".local/bin/memo"
        self.assertEqual(binary.read_text(), "binary for aarch64-apple-darwin")
        self.assertTrue(binary.stat().st_mode & 0o111)
        self.assertEqual(profile.read_text().count('export PATH="$HOME/.local/bin:$PATH"'), 1)
        self.assertIn("export EXISTING_SETTING=yes", profile.read_text())

    def test_all_supported_platforms_select_the_matching_asset(self):
        for system, arch, target in (("Darwin", "x86_64", "x86_64-apple-darwin"), ("Linux", "x86_64", "x86_64-unknown-linux-musl"), ("Linux", "aarch64", "aarch64-unknown-linux-musl")):
            with self.subTest(target=target):
                destination = self.home / target
                self.env.update(MEMO_TEST_OS=system, MEMO_TEST_ARCH=arch, MEMO_INSTALL_DIR=str(destination))
                result = self.run_installer()
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((destination / "memo").read_text(), f"binary for {target}")
        self.assertFalse((self.home / ".zshrc").exists())

    def test_bad_checksum_preserves_existing_executable(self):
        binary = self.home / ".local/bin/memo"
        binary.parent.mkdir(parents=True)
        binary.write_text("existing memo")
        asset = self.assets / "memo-aarch64-apple-darwin.tar.gz"
        asset.write_bytes(asset.read_bytes() + b"corruption")
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Checksum verification failed", result.stderr)
        self.assertEqual(binary.read_text(), "existing memo")
        self.assertFalse(list(binary.parent.glob(".memo.*")))

    def test_missing_release_asset_does_not_install(self):
        (self.assets / "memo-aarch64-apple-darwin.tar.gz").unlink()
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.home / ".local/bin/memo").exists())

    def test_unsupported_platform_does_not_modify_profile(self):
        self.env["MEMO_TEST_OS"] = "Windows_NT"
        result = self.run_installer()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.home / ".zshrc").exists())

    def test_invalid_version_is_rejected(self):
        self.env["MEMO_VERSION"] = "v1/../../other"
        self.assertNotEqual(self.run_installer().returncode, 0)

    def test_existing_path_does_not_modify_profile(self):
        self.env["PATH"] = f"{self.home}/.local/bin:{self.env['PATH']}"
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.home / ".zshrc").exists())


if __name__ == "__main__":
    unittest.main()
